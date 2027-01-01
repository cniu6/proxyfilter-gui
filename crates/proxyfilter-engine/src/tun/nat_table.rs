//! Pure-Rust NAT table and zero-copy RFC 1624 TCP rewriters for the Windows
//! System Stack TUN mode.
//!
//! Apps send TCP packets addressed to arbitrary destinations into the Wintun
//! interface (`src = tun_ip:app_port, dst = orig_dst`). Leg 1 rewrites each
//! packet to `src = peer_ip:nat_port, dst = tun_ip:relay_port` so the host
//! OS TCP stack delivers it directly to our local `TcpListener` bound on
//! `tun_ip:relay_port` with full kernel windowing, CUBIC, and SACK. Leg 2
//! rewrites replies back to `src = orig_dst, dst = tun_ip:app_port`.

use crate::windivert_engine::nat::{csum_update_bytes, csum_update_u16, inspect_packet};
use parking_lot::RwLock;
use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

const NAT_PORT_MIN: u16 = 10_000;
const NAT_PORT_MAX: u16 = 65_000;

/// Peer address inside the TUN `/30` subnet (`.253 -> .254`).
pub(crate) fn peer_ipv4(tun: Ipv4Addr) -> Ipv4Addr {
    let raw = u32::from(tun);
    let host = raw & 3;
    let peer = match host {
        1 => raw + 1,
        2 => raw - 1,
        _ => raw ^ 3,
    };
    Ipv4Addr::from(peer)
}

/// Peer address inside the TUN `/64` prefix (`::1 -> ::2`).
pub(crate) fn peer_ipv6(tun: Ipv6Addr) -> Ipv6Addr {
    let mut octets = tun.octets();
    octets[15] = if octets[15] == 1 { 2 } else { octets[15] ^ 3 };
    Ipv6Addr::from(octets)
}

/// Metadata retained for one NAT'd TCP connection.
pub(crate) struct NatSlot {
    pub orig_src: SocketAddr,
    pub orig_dst: SocketAddr,
    /// Relative millisecond timestamp recorded when the relay task finishes; 0 while active.
    closed_at_ms: AtomicU64,
    created_at_ms: u64,
    /// Set once the listener hands the connection over. Until then no task
    /// will ever close the slot, so an abandoned handshake has to expire.
    accepted: AtomicBool,
    /// The table's count of connections not yet closed.
    open: Arc<AtomicUsize>,
}

impl NatSlot {
    /// Mark this slot closed so the packet thread reaps it after the grace period.
    pub(crate) fn mark_closed(&self, epoch: Instant) {
        let ms = epoch.elapsed().as_millis().min(u64::MAX as u128).max(1) as u64;
        // Only the first close leaves the count.
        if self
            .closed_at_ms
            .compare_exchange(0, ms, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
        {
            self.open.fetch_sub(1, Ordering::AcqRel);
        }
    }

    pub(crate) fn mark_accepted(&self) {
        self.accepted.store(true, Ordering::Release);
    }

    pub(crate) fn is_closed(&self) -> bool {
        self.closed_at_ms.load(Ordering::Acquire) != 0
    }
}

/// Shared listener-side map from `(is_ipv6, nat_port)` to the NAT slot.
pub(crate) type SharedNatMap = Arc<RwLock<HashMap<(bool, u16), Arc<NatSlot>>>>;

/// Packet-thread-owned NAT table with O(1) lock-free reverse lookup arrays and
/// a small shared map consulted only when the TCP listener accepts a connection.
pub(crate) struct SystemNatTable {
    epoch: Instant,
    fwd: HashMap<(bool, u16, SocketAddr), u16>,
    rev_v4: Box<[Option<Arc<NatSlot>>]>,
    rev_v6: Box<[Option<Arc<NatSlot>>]>,
    shared: SharedNatMap,
    next_port: u16,
    /// Connections not yet closed. A closed one keeps its port for the grace
    /// period but no longer counts against the limit: at a few hundred new
    /// connections a second, counting it refused every further one.
    open: Arc<AtomicUsize>,
}

impl SystemNatTable {
    pub(crate) fn new() -> Self {
        Self {
            epoch: Instant::now(),
            fwd: HashMap::with_capacity(256),
            rev_v4: vec![None; 65_536].into_boxed_slice(),
            rev_v6: vec![None; 65_536].into_boxed_slice(),
            shared: Arc::new(RwLock::new(HashMap::with_capacity(256))),
            next_port: NAT_PORT_MIN,
            open: Arc::default(),
        }
    }

    pub(crate) fn epoch(&self) -> Instant {
        self.epoch
    }

    pub(crate) fn shared(&self) -> SharedNatMap {
        Arc::clone(&self.shared)
    }

    /// Look up the synthetic NAT port assigned to an existing outbound flow.
    #[inline]
    pub(crate) fn lookup_fwd(&self, is_ipv6: bool, app_port: u16, dst: SocketAddr) -> Option<u16> {
        self.fwd.get(&(is_ipv6, app_port, dst)).copied()
    }

    /// O(1) lock-free reverse lookup used for every Leg 2 reply packet.
    #[inline]
    pub(crate) fn lookup_rev(&self, is_ipv6: bool, nat_port: u16) -> Option<&NatSlot> {
        let slot = if is_ipv6 {
            &self.rev_v6[usize::from(nat_port)]
        } else {
            &self.rev_v4[usize::from(nat_port)]
        };
        slot.as_deref()
    }

    /// Allocate a fresh monotonically rotating NAT port for a SYN packet, or
    /// reuse the existing open mapping when the client retransmits its SYN.
    pub(crate) fn lookup_or_allocate_syn(
        &mut self,
        is_ipv6: bool,
        src: SocketAddr,
        dst: SocketAddr,
        limit: usize,
    ) -> Option<u16> {
        let fwd_key = (is_ipv6, src.port(), dst);
        if let Some(&existing) = self.fwd.get(&fwd_key) {
            if let Some(slot) = self.lookup_rev(is_ipv6, existing) {
                if !slot.is_closed() && slot.orig_src == src && slot.orig_dst == dst {
                    return Some(existing);
                }
            }
            // Previous connection on the same tuple has closed: allocate a fresh
            // NAT port so the OS never confuses the new SYN with TIME_WAIT state.
            self.fwd.remove(&fwd_key);
        }
        if self.open.load(Ordering::Acquire) >= limit {
            return None;
        }
        let span = usize::from(NAT_PORT_MAX - NAT_PORT_MIN + 1);
        let rev = if is_ipv6 {
            &mut self.rev_v6
        } else {
            &mut self.rev_v4
        };
        let mut chosen = None;
        for _ in 0..span {
            let port = self.next_port;
            self.next_port = if port >= NAT_PORT_MAX {
                NAT_PORT_MIN
            } else {
                port + 1
            };
            if rev[usize::from(port)].is_none() {
                chosen = Some(port);
                break;
            }
        }
        let nat_port = chosen?;
        let slot = Arc::new(NatSlot {
            orig_src: src,
            orig_dst: dst,
            closed_at_ms: AtomicU64::new(0),
            created_at_ms: self.epoch.elapsed().as_millis().min(u64::MAX as u128) as u64,
            accepted: AtomicBool::new(false),
            open: Arc::clone(&self.open),
        });
        rev[usize::from(nat_port)] = Some(Arc::clone(&slot));
        self.fwd.insert(fwd_key, nat_port);
        self.shared.write().insert((is_ipv6, nat_port), slot);
        self.open.fetch_add(1, Ordering::AcqRel);
        Some(nat_port)
    }

    /// Reap slots that have remained closed longer than `grace`, and those the
    /// listener has not accepted within `unaccepted`.
    pub(crate) fn prune_closed(&mut self, grace: Duration, unaccepted: Duration) {
        let now_ms = self.epoch.elapsed().as_millis().min(u64::MAX as u128) as u64;
        let grace_ms = grace.as_millis().min(u64::MAX as u128) as u64;
        let unaccepted_ms = unaccepted.as_millis().min(u64::MAX as u128) as u64;
        let mut expired = Vec::new();
        for is_ipv6 in [false, true] {
            let rev = if is_ipv6 {
                &mut self.rev_v6
            } else {
                &mut self.rev_v4
            };
            for port in NAT_PORT_MIN..=NAT_PORT_MAX {
                let drop_it = rev[usize::from(port)].as_ref().is_some_and(|slot| {
                    let closed = slot.closed_at_ms.load(Ordering::Acquire);
                    if closed != 0 {
                        now_ms.saturating_sub(closed) >= grace_ms
                    } else {
                        !slot.accepted.load(Ordering::Acquire)
                            && now_ms.saturating_sub(slot.created_at_ms) >= unaccepted_ms
                    }
                });
                if drop_it {
                    if let Some(slot) = rev[usize::from(port)].take() {
                        let key = (is_ipv6, slot.orig_src.port(), slot.orig_dst);
                        if self.fwd.get(&key) == Some(&port) {
                            self.fwd.remove(&key);
                        }
                        // An unaccepted one was never closed.
                        slot.mark_closed(self.epoch);
                        expired.push((is_ipv6, port));
                    }
                }
            }
        }
        if !expired.is_empty() {
            let mut shared = self.shared.write();
            for key in expired {
                shared.remove(&key);
            }
        }
    }
}

/// Rewrite a Leg 1 TCP packet (`tun_ip:app_port -> orig_dst`) in-place into
/// (`peer_ip:nat_port -> tun_ip:relay_port`) using O(1) RFC 1624 checksum updates.
pub(crate) fn rewrite_tcp_leg1(
    pkt: &mut [u8],
    peer_ip: IpAddr,
    tun_ip: IpAddr,
    nat_port: u16,
    relay_port: u16,
) -> bool {
    let Some(meta) = inspect_packet(pkt) else {
        return false;
    };
    if meta.proto != 6 {
        return false;
    }
    let old_sport = meta.src.port();
    let old_dport = meta.dst.port();
    let csum_off = meta.l4_offset + 16;
    match (meta.is_ipv6, peer_ip, tun_ip) {
        (false, IpAddr::V4(peer), IpAddr::V4(tun)) => {
            let old_src = [pkt[12], pkt[13], pkt[14], pkt[15]];
            let old_dst = [pkt[16], pkt[17], pkt[18], pkt[19]];
            let new_src = peer.octets();
            let new_dst = tun.octets();
            pkt[12..16].copy_from_slice(&new_src);
            pkt[16..20].copy_from_slice(&new_dst);
            pkt[meta.l4_offset..meta.l4_offset + 2].copy_from_slice(&nat_port.to_be_bytes());
            pkt[meta.l4_offset + 2..meta.l4_offset + 4].copy_from_slice(&relay_port.to_be_bytes());

            let ip_csum = u16::from_be_bytes([pkt[10], pkt[11]]);
            let ip_csum = csum_update_bytes(ip_csum, &old_src, &new_src);
            let ip_csum = csum_update_bytes(ip_csum, &old_dst, &new_dst);
            pkt[10..12].copy_from_slice(&ip_csum.to_be_bytes());

            let tcp_csum = u16::from_be_bytes([pkt[csum_off], pkt[csum_off + 1]]);
            let tcp_csum = csum_update_bytes(tcp_csum, &old_src, &new_src);
            let tcp_csum = csum_update_bytes(tcp_csum, &old_dst, &new_dst);
            let tcp_csum = csum_update_u16(tcp_csum, old_sport, nat_port);
            let tcp_csum = csum_update_u16(tcp_csum, old_dport, relay_port);
            pkt[csum_off..csum_off + 2].copy_from_slice(&tcp_csum.to_be_bytes());
            true
        }
        (true, IpAddr::V6(peer), IpAddr::V6(tun)) => {
            let mut old_src = [0u8; 16];
            let mut old_dst = [0u8; 16];
            old_src.copy_from_slice(&pkt[8..24]);
            old_dst.copy_from_slice(&pkt[24..40]);
            let new_src = peer.octets();
            let new_dst = tun.octets();
            pkt[8..24].copy_from_slice(&new_src);
            pkt[24..40].copy_from_slice(&new_dst);
            pkt[meta.l4_offset..meta.l4_offset + 2].copy_from_slice(&nat_port.to_be_bytes());
            pkt[meta.l4_offset + 2..meta.l4_offset + 4].copy_from_slice(&relay_port.to_be_bytes());

            let tcp_csum = u16::from_be_bytes([pkt[csum_off], pkt[csum_off + 1]]);
            let tcp_csum = csum_update_bytes(tcp_csum, &old_src, &new_src);
            let tcp_csum = csum_update_bytes(tcp_csum, &old_dst, &new_dst);
            let tcp_csum = csum_update_u16(tcp_csum, old_sport, nat_port);
            let tcp_csum = csum_update_u16(tcp_csum, old_dport, relay_port);
            pkt[csum_off..csum_off + 2].copy_from_slice(&tcp_csum.to_be_bytes());
            true
        }
        _ => false,
    }
}

/// Rewrite a Leg 2 TCP reply (`tun_ip:relay_port -> peer_ip:nat_port`) in-place
/// back into (`orig_dst -> tun_ip:app_port`) using O(1) RFC 1624 checksum updates.
pub(crate) fn rewrite_tcp_leg2(
    pkt: &mut [u8],
    orig_dst: SocketAddr,
    tun_ip: IpAddr,
    app_port: u16,
) -> bool {
    let Some(meta) = inspect_packet(pkt) else {
        return false;
    };
    if meta.proto != 6 {
        return false;
    }
    let old_sport = meta.src.port();
    let old_dport = meta.dst.port();
    let new_sport = orig_dst.port();
    let csum_off = meta.l4_offset + 16;
    match (meta.is_ipv6, orig_dst.ip(), tun_ip) {
        (false, IpAddr::V4(dst), IpAddr::V4(tun)) => {
            let old_src = [pkt[12], pkt[13], pkt[14], pkt[15]];
            let old_dst = [pkt[16], pkt[17], pkt[18], pkt[19]];
            let new_src = dst.octets();
            let new_dst = tun.octets();
            pkt[12..16].copy_from_slice(&new_src);
            pkt[16..20].copy_from_slice(&new_dst);
            pkt[meta.l4_offset..meta.l4_offset + 2].copy_from_slice(&new_sport.to_be_bytes());
            pkt[meta.l4_offset + 2..meta.l4_offset + 4].copy_from_slice(&app_port.to_be_bytes());

            let ip_csum = u16::from_be_bytes([pkt[10], pkt[11]]);
            let ip_csum = csum_update_bytes(ip_csum, &old_src, &new_src);
            let ip_csum = csum_update_bytes(ip_csum, &old_dst, &new_dst);
            pkt[10..12].copy_from_slice(&ip_csum.to_be_bytes());

            let tcp_csum = u16::from_be_bytes([pkt[csum_off], pkt[csum_off + 1]]);
            let tcp_csum = csum_update_bytes(tcp_csum, &old_src, &new_src);
            let tcp_csum = csum_update_bytes(tcp_csum, &old_dst, &new_dst);
            let tcp_csum = csum_update_u16(tcp_csum, old_sport, new_sport);
            let tcp_csum = csum_update_u16(tcp_csum, old_dport, app_port);
            pkt[csum_off..csum_off + 2].copy_from_slice(&tcp_csum.to_be_bytes());
            true
        }
        (true, IpAddr::V6(dst), IpAddr::V6(tun)) => {
            let mut old_src = [0u8; 16];
            let mut old_dst = [0u8; 16];
            old_src.copy_from_slice(&pkt[8..24]);
            old_dst.copy_from_slice(&pkt[24..40]);
            let new_src = dst.octets();
            let new_dst = tun.octets();
            pkt[8..24].copy_from_slice(&new_src);
            pkt[24..40].copy_from_slice(&new_dst);
            pkt[meta.l4_offset..meta.l4_offset + 2].copy_from_slice(&new_sport.to_be_bytes());
            pkt[meta.l4_offset + 2..meta.l4_offset + 4].copy_from_slice(&app_port.to_be_bytes());

            let tcp_csum = u16::from_be_bytes([pkt[csum_off], pkt[csum_off + 1]]);
            let tcp_csum = csum_update_bytes(tcp_csum, &old_src, &new_src);
            let tcp_csum = csum_update_bytes(tcp_csum, &old_dst, &new_dst);
            let tcp_csum = csum_update_u16(tcp_csum, old_sport, new_sport);
            let tcp_csum = csum_update_u16(tcp_csum, old_dport, app_port);
            pkt[csum_off..csum_off + 2].copy_from_slice(&tcp_csum.to_be_bytes());
            true
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::windivert_engine::nat::recalc_checksums;

    #[test]
    fn peer_addresses_stay_in_subnet_and_differ_from_tun() {
        let tun4 = Ipv4Addr::new(172, 31, 255, 253);
        assert_eq!(peer_ipv4(tun4), Ipv4Addr::new(172, 31, 255, 254));
        assert_eq!(
            peer_ipv4(Ipv4Addr::new(10, 0, 0, 2)),
            Ipv4Addr::new(10, 0, 0, 1)
        );
        let tun6 = Ipv6Addr::new(0xfd00, 0x0198, 0x0018, 0, 0, 0, 0, 1);
        assert_eq!(
            peer_ipv6(tun6),
            Ipv6Addr::new(0xfd00, 0x0198, 0x0018, 0, 0, 0, 0, 2)
        );
    }

    #[test]
    fn nat_table_rotates_ports_reuses_open_syn_and_prunes_closed() {
        let mut nat = SystemNatTable::new();
        let src: SocketAddr = "172.31.255.253:50000".parse().unwrap();
        let dst: SocketAddr = "198.51.100.7:443".parse().unwrap();

        let p1 = nat.lookup_or_allocate_syn(false, src, dst, 64).unwrap();
        // Retransmitted SYN reuses the active port.
        assert_eq!(nat.lookup_or_allocate_syn(false, src, dst, 64), Some(p1));
        assert_eq!(nat.lookup_fwd(false, src.port(), dst), Some(p1));
        assert_eq!(nat.lookup_rev(false, p1).unwrap().orig_dst, dst);

        // Once closed, a new SYN on the same 4-tuple gets a fresh port to dodge TIME_WAIT.
        nat.lookup_rev(false, p1).unwrap().mark_closed(nat.epoch());
        let p2 = nat.lookup_or_allocate_syn(false, src, dst, 64).unwrap();
        assert_ne!(p1, p2);

        nat.prune_closed(Duration::ZERO, Duration::from_secs(60));
        assert!(nat.lookup_rev(false, p1).is_none());
        assert!(nat.lookup_rev(false, p2).is_some());
        assert_eq!(nat.lookup_fwd(false, src.port(), dst), Some(p2));
    }

    #[test]
    fn closed_connections_in_their_grace_period_do_not_use_up_the_limit() {
        let mut nat = SystemNatTable::new();
        let src: SocketAddr = "172.31.255.253:50000".parse().unwrap();
        // Far more short connections than the limit, none pruned yet.
        for host in 1..=50u8 {
            let dst = SocketAddr::from(([198, 51, 100, host], 443));
            let port = nat.lookup_or_allocate_syn(false, src, dst, 2).unwrap();
            let slot = nat.lookup_rev(false, port).unwrap();
            slot.mark_closed(nat.epoch());
            slot.mark_closed(nat.epoch());
        }
        // Open ones still count.
        let open = |host: u8| SocketAddr::from(([198, 51, 101, host], 443));
        assert!(nat.lookup_or_allocate_syn(false, src, open(1), 2).is_some());
        assert!(nat.lookup_or_allocate_syn(false, src, open(2), 2).is_some());
        assert!(nat.lookup_or_allocate_syn(false, src, open(3), 2).is_none());
        nat.prune_closed(Duration::ZERO, Duration::from_secs(60));
        assert!(nat.lookup_or_allocate_syn(false, src, open(3), 2).is_none());
    }

    #[test]
    fn a_handshake_the_listener_never_accepted_is_reaped() {
        let mut nat = SystemNatTable::new();
        let src: SocketAddr = "172.31.255.253:50000".parse().unwrap();
        let dst: SocketAddr = "198.51.100.7:443".parse().unwrap();
        let other: SocketAddr = "198.51.100.8:443".parse().unwrap();
        // The app gave up before the kernel handed the connection over.
        let lost = nat.lookup_or_allocate_syn(false, src, dst, 2).unwrap();
        let served = nat.lookup_or_allocate_syn(false, src, other, 2).unwrap();
        nat.lookup_rev(false, served).unwrap().mark_accepted();

        nat.prune_closed(Duration::from_secs(10), Duration::from_secs(60));
        assert!(
            nat.lookup_rev(false, lost).is_some(),
            "still within its time"
        );
        nat.prune_closed(Duration::from_secs(10), Duration::ZERO);
        assert!(nat.lookup_rev(false, lost).is_none());
        assert_eq!(nat.lookup_fwd(false, src.port(), dst), None);
        // A long-lived connection stays, however old.
        assert!(nat.lookup_rev(false, served).is_some());
        assert!(
            nat.lookup_or_allocate_syn(false, src, dst, 2).is_some(),
            "the slot no longer counts against the limit"
        );
    }

    #[test]
    fn tcp_leg1_and_leg2_rewrites_match_full_checksums_for_v4_and_v6() {
        let tun4 = Ipv4Addr::new(172, 31, 255, 253);
        let peer4 = peer_ipv4(tun4);
        let dst4 = Ipv4Addr::new(198, 51, 100, 7);
        for len in [0usize, 1, 7, 1460] {
            let mut pkt = vec![0u8; 40 + len];
            pkt[0] = 0x45;
            let total = pkt.len() as u16;
            pkt[2..4].copy_from_slice(&total.to_be_bytes());
            pkt[8] = 64;
            pkt[9] = 6;
            pkt[12..16].copy_from_slice(&tun4.octets());
            pkt[16..20].copy_from_slice(&dst4.octets());
            pkt[20..22].copy_from_slice(&51234u16.to_be_bytes());
            pkt[22..24].copy_from_slice(&443u16.to_be_bytes());
            pkt[32] = 0x50;
            pkt[33] = 0x18;
            for (i, b) in pkt[40..].iter_mut().enumerate() {
                *b = (i * 19 + 5) as u8;
            }
            assert!(recalc_checksums(&mut pkt));

            let mut inc = pkt.clone();
            assert!(rewrite_tcp_leg1(
                &mut inc,
                peer4.into(),
                tun4.into(),
                10001,
                45000
            ));
            let mut full = inc.clone();
            assert!(recalc_checksums(&mut full));
            assert_eq!(inc, full, "v4 leg1 len={len}");

            let mut reply = inc.clone();
            assert!(rewrite_tcp_leg2(
                &mut reply,
                SocketAddr::new(dst4.into(), 443),
                tun4.into(),
                51234,
            ));
            let mut reply_full = reply.clone();
            assert!(recalc_checksums(&mut reply_full));
            assert_eq!(reply, reply_full, "v4 leg2 len={len}");
        }

        let tun6 = Ipv6Addr::new(0xfd00, 0x0198, 0x0018, 0, 0, 0, 0, 1);
        let peer6 = peer_ipv6(tun6);
        let dst6 = Ipv6Addr::new(0x2606, 0x4700, 0x4700, 0, 0, 0, 0, 0x1111);
        let mut pkt6 = vec![0u8; 67];
        pkt6[0] = 0x60;
        pkt6[4..6].copy_from_slice(&27u16.to_be_bytes());
        pkt6[6] = 6;
        pkt6[7] = 64;
        pkt6[8..24].copy_from_slice(&tun6.octets());
        pkt6[24..40].copy_from_slice(&dst6.octets());
        pkt6[40..42].copy_from_slice(&52000u16.to_be_bytes());
        pkt6[42..44].copy_from_slice(&443u16.to_be_bytes());
        pkt6[52] = 0x50;
        pkt6[60..].copy_from_slice(b"abcdefg");
        assert!(recalc_checksums(&mut pkt6));

        let mut inc6 = pkt6.clone();
        assert!(rewrite_tcp_leg1(
            &mut inc6,
            peer6.into(),
            tun6.into(),
            10002,
            46000
        ));
        let mut full6 = inc6.clone();
        assert!(recalc_checksums(&mut full6));
        assert_eq!(inc6, full6, "v6 leg1");

        let mut rep6 = inc6.clone();
        assert!(rewrite_tcp_leg2(
            &mut rep6,
            SocketAddr::new(dst6.into(), 443),
            tun6.into(),
            52000,
        ));
        let mut rep6_full = rep6.clone();
        assert!(recalc_checksums(&mut rep6_full));
        assert_eq!(rep6, rep6_full, "v6 leg2");
    }
}
