//! Pure-Rust ProxyBridge-style WinDivert packet NAT, RFC 1071 checksum
//! recalculator, lock-free 65536-port decision bitmap, and filter builder.
//!
//! Kept OS-independent so all NAT packet rewrites, checksum calculations,
//! peer verification, and lock-free port caching are verified headlessly.

use parking_lot::RwLock;
use proxyfilter_core::RuleAction;
use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Instant;

/// Lock-free decision cache for 65536 ports per address family (two 16 KiB
/// atomic bitmaps: `decided` + `direct`). IPv4 and IPv6 occupy disjoint halves
/// so an established DIRECT decision for one family can never be reused by an
/// unrelated flow of the other family that happens to pick the same port.
pub struct PortDecisionBitmap {
    decided: Box<[AtomicU32; 4096]>,
    direct: Box<[AtomicU32; 4096]>,
}

#[inline]
fn bitmap_index(port: u16, is_ipv6: bool) -> usize {
    port as usize + if is_ipv6 { 65_536 } else { 0 }
}

impl Default for PortDecisionBitmap {
    fn default() -> Self {
        Self::new()
    }
}

impl PortDecisionBitmap {
    pub fn new() -> Self {
        Self {
            decided: Box::new(std::array::from_fn(|_| AtomicU32::new(0))),
            direct: Box::new(std::array::from_fn(|_| AtomicU32::new(0))),
        }
    }

    #[inline]
    pub fn lookup(&self, port: u16, is_ipv6: bool) -> Option<bool> {
        let index = bitmap_index(port, is_ipv6);
        let word = index >> 5;
        let bit = 1u32 << (index & 31);
        if (self.decided[word].load(Ordering::Acquire) & bit) == 0 {
            return None;
        }
        Some((self.direct[word].load(Ordering::Acquire) & bit) != 0)
    }

    #[inline]
    pub fn mark_direct(&self, port: u16, is_ipv6: bool) {
        let index = bitmap_index(port, is_ipv6);
        let word = index >> 5;
        let bit = 1u32 << (index & 31);
        self.direct[word].fetch_or(bit, Ordering::Release);
        self.decided[word].fetch_or(bit, Ordering::Release);
    }

    #[inline]
    pub fn mark_intercept(&self, port: u16, is_ipv6: bool) {
        let index = bitmap_index(port, is_ipv6);
        let word = index >> 5;
        let bit = 1u32 << (index & 31);
        self.direct[word].fetch_and(!bit, Ordering::Release);
        self.decided[word].fetch_or(bit, Ordering::Release);
    }

    #[inline]
    pub fn clear_port(&self, port: u16, is_ipv6: bool) {
        let index = bitmap_index(port, is_ipv6);
        let word = index >> 5;
        let bit = 1u32 << (index & 31);
        self.decided[word].fetch_and(!bit, Ordering::Release);
        self.direct[word].fetch_and(!bit, Ordering::Release);
    }

    pub fn clear_all(&self) {
        for i in 0..4096 {
            self.decided[i].store(0, Ordering::Release);
            self.direct[i].store(0, Ordering::Release);
        }
    }
}

/// Active diverted TCP/UDP flow record keyed by `(proto, is_ipv6, client_src_port)`.
#[derive(Debug, Clone)]
pub struct DivertedFlow {
    pub orig_src: SocketAddr,
    pub orig_dst: SocketAddr,
    pub pid: u32,
    pub process_name: String,
    pub process_path: String,
    pub rule_name: String,
    pub action: RuleAction,
    pub via_nic: Option<String>,
    pub nic_missing_policy: proxyfilter_core::NicMissingPolicy,
    pub created_at: Instant,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FlowKey {
    pub proto: u8,
    pub is_ipv6: bool,
    pub src_port: u16,
}

impl FlowKey {
    /// Build a relay-side flow key from an accepted peer address.
    ///
    /// Dual-stack Winsock sockets can report IPv4 peers as IPv4-mapped IPv6
    /// (`::ffff:a.b.c.d`). `SocketAddr::is_ipv6()` stays true for those, so
    /// the packet-side key (built from the real IP header version) would never
    /// match. Canonicalizing first keeps both sides on the same address family.
    pub fn from_peer(proto: u8, peer: SocketAddr) -> Self {
        Self {
            proto,
            is_ipv6: peer.ip().to_canonical().is_ipv6(),
            src_port: peer.port(),
        }
    }
}

/// Concurrent NAT flow map connecting packet-level WinDivert rewrites to local relay sockets.
pub struct DivertedFlowTable {
    entries: RwLock<HashMap<FlowKey, DivertedFlow>>,
}

impl Default for DivertedFlowTable {
    fn default() -> Self {
        Self::new()
    }
}

impl DivertedFlowTable {
    pub fn new() -> Self {
        Self {
            entries: RwLock::new(HashMap::new()),
        }
    }

    pub fn insert(&self, key: FlowKey, flow: DivertedFlow) {
        self.entries.write().insert(key, flow);
    }

    pub fn get(&self, key: &FlowKey) -> Option<DivertedFlow> {
        self.entries.read().get(key).cloned()
    }

    pub fn remove(&self, key: &FlowKey) -> Option<DivertedFlow> {
        self.entries.write().remove(key)
    }

    pub fn len(&self) -> usize {
        self.entries.read().len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.read().is_empty()
    }

    pub fn prune_older_than(&self, max_age: std::time::Duration) {
        self.entries
            .write()
            .retain(|_, flow| flow.created_at.elapsed() < max_age);
    }
}

/// Verify that an incoming connection on our local relay actually originates from
/// the exact source IP recorded in the diverted flow (prevents local spoofing).
pub fn relay_peer_matches(peer_ip: IpAddr, orig_src_ip: IpAddr) -> bool {
    let a = peer_ip.to_canonical();
    let b = orig_src_ip.to_canonical();
    a == b || (a.is_loopback() && b.is_loopback())
}

/// Build the exact loop-safe WinDivert 2.2 capture filter string:
/// - `not impostor`: never re-capture our own re-injected NAT packets.
/// - Excludes DHCP v4/v6 ports (67, 68, 546, 547) to avoid breaking network leases.
/// - Captures outbound TCP/UDP plus outbound return legs from our own local relay ports.
///
/// WinDivert's `tcp.*`/`udp.*` port fields apply to both IPv4 and IPv6 packets,
/// so the filter needs no family qualifier for the dual-stack relays.
pub fn build_divert_filter(tcp_relay_port: u16, udp_relay_port: u16) -> String {
    format!(
        "not impostor and outbound and (\
         (tcp and (tcp.DstPort != 0 or tcp.SrcPort == {tcp_relay_port})) or \
         (udp and udp.DstPort != 67 and udp.DstPort != 68 and udp.DstPort != 546 and udp.DstPort != 547 \
          and (udp.DstPort != 0 or udp.SrcPort == {udp_relay_port}))\
        )"
    )
}

/// Parsed IP + L4 header offsets for zero-allocation in-place NAT rewriting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PacketMeta {
    pub is_ipv6: bool,
    pub proto: u8,
    pub l4_offset: usize,
    pub total_len: usize,
    pub src: SocketAddr,
    pub dst: SocketAddr,
    pub tcp_flags: u8,
}

/// Inspect raw IPv4/IPv6 TCP or UDP packet headers without allocating.
pub fn inspect_packet(pkt: &[u8]) -> Option<PacketMeta> {
    let ver = (*pkt.first()?) >> 4;
    match ver {
        4 => {
            if pkt.len() < 20 {
                return None;
            }
            let ihl = ((pkt[0] & 0x0F) as usize) * 4;
            let total_len = u16::from_be_bytes([pkt[2], pkt[3]]) as usize;
            if ihl < 20 || total_len < ihl || total_len > pkt.len() {
                return None;
            }
            let proto = pkt[9];
            let src_ip = IpAddr::V4(Ipv4Addr::new(pkt[12], pkt[13], pkt[14], pkt[15]));
            let dst_ip = IpAddr::V4(Ipv4Addr::new(pkt[16], pkt[17], pkt[18], pkt[19]));
            inspect_l4(
                false,
                proto,
                ihl,
                total_len,
                src_ip,
                dst_ip,
                &pkt[ihl..total_len],
            )
        }
        6 => {
            if pkt.len() < 40 {
                return None;
            }
            let payload_len = u16::from_be_bytes([pkt[4], pkt[5]]) as usize;
            let total_len = 40 + payload_len;
            if total_len > pkt.len() {
                return None;
            }
            let proto = pkt[6];
            let mut s = [0u8; 16];
            let mut d = [0u8; 16];
            s.copy_from_slice(&pkt[8..24]);
            d.copy_from_slice(&pkt[24..40]);
            inspect_l4(
                true,
                proto,
                40,
                total_len,
                IpAddr::V6(Ipv6Addr::from(s)),
                IpAddr::V6(Ipv6Addr::from(d)),
                &pkt[40..total_len],
            )
        }
        _ => None,
    }
}

fn inspect_l4(
    is_ipv6: bool,
    proto: u8,
    l4_offset: usize,
    total_len: usize,
    src_ip: IpAddr,
    dst_ip: IpAddr,
    l4: &[u8],
) -> Option<PacketMeta> {
    match proto {
        6 => {
            if l4.len() < 20 {
                return None;
            }
            let src_port = u16::from_be_bytes([l4[0], l4[1]]);
            let dst_port = u16::from_be_bytes([l4[2], l4[3]]);
            Some(PacketMeta {
                is_ipv6,
                proto,
                l4_offset,
                total_len,
                src: SocketAddr::new(src_ip, src_port),
                dst: SocketAddr::new(dst_ip, dst_port),
                tcp_flags: l4[13],
            })
        }
        17 => {
            if l4.len() < 8 {
                return None;
            }
            let src_port = u16::from_be_bytes([l4[0], l4[1]]);
            let dst_port = u16::from_be_bytes([l4[2], l4[3]]);
            Some(PacketMeta {
                is_ipv6,
                proto,
                l4_offset,
                total_len,
                src: SocketAddr::new(src_ip, src_port),
                dst: SocketAddr::new(dst_ip, dst_port),
                tcp_flags: 0,
            })
        }
        _ => None,
    }
}

fn rfc1071_checksum(mut sum: u32, data: &[u8]) -> u16 {
    let (chunks, rem) = data.as_chunks::<2>();
    for c in chunks {
        sum += u32::from(u16::from_be_bytes(*c));
    }
    if let Some(&b) = rem.first() {
        sum += u32::from(b) << 8;
    }
    while (sum >> 16) != 0 {
        sum = (sum & 0xFFFF) + (sum >> 16);
    }
    !(sum as u16)
}

/// Recalculate IPv4 header checksum and TCP/UDP transport checksum in-place.
pub fn recalc_checksums(pkt: &mut [u8]) -> bool {
    let Some(meta) = inspect_packet(pkt) else {
        return false;
    };
    let l4_len = meta.total_len - meta.l4_offset;

    let mut pseudo = 0u32;
    if !meta.is_ipv6 {
        // IPv4 header checksum
        pkt[10] = 0;
        pkt[11] = 0;
        let ip_csum = rfc1071_checksum(0, &pkt[..meta.l4_offset]);
        pkt[10..12].copy_from_slice(&ip_csum.to_be_bytes());
        for c in pkt[12..20].as_chunks::<2>().0 {
            pseudo += u32::from(u16::from_be_bytes(*c));
        }
    } else {
        for c in pkt[8..40].as_chunks::<2>().0 {
            pseudo += u32::from(u16::from_be_bytes(*c));
        }
    }
    pseudo += u32::from(meta.proto) + l4_len as u32;

    match meta.proto {
        6 => {
            let csum_off = meta.l4_offset + 16;
            pkt[csum_off] = 0;
            pkt[csum_off + 1] = 0;
            let csum = rfc1071_checksum(pseudo, &pkt[meta.l4_offset..meta.total_len]);
            pkt[csum_off..csum_off + 2].copy_from_slice(&csum.to_be_bytes());
            true
        }
        17 => {
            let csum_off = meta.l4_offset + 6;
            pkt[csum_off] = 0;
            pkt[csum_off + 1] = 0;
            let mut csum = rfc1071_checksum(pseudo, &pkt[meta.l4_offset..meta.total_len]);
            if csum == 0 {
                csum = 0xFFFF;
            }
            pkt[csum_off..csum_off + 2].copy_from_slice(&csum.to_be_bytes());
            true
        }
        _ => false,
    }
}

/// NAT rewrite Leg 1 (Outbound client packet -> Local relay):
/// Sets `dst_ip = src_ip` and `dst_port = relay_port`, then recalculates checksums.
/// Caller flips `WinDivertAddress` direction to Inbound so Windows delivers it to the local relay.
pub fn rewrite_outbound_to_relay(pkt: &mut [u8], relay_port: u16) -> Option<PacketMeta> {
    let meta = inspect_packet(pkt)?;
    if !meta.is_ipv6 {
        let mut src_bytes = [0u8; 4];
        src_bytes.copy_from_slice(&pkt[12..16]);
        pkt[16..20].copy_from_slice(&src_bytes);
    } else {
        let mut src_bytes = [0u8; 16];
        src_bytes.copy_from_slice(&pkt[8..24]);
        pkt[24..40].copy_from_slice(&src_bytes);
    }
    pkt[meta.l4_offset + 2..meta.l4_offset + 4].copy_from_slice(&relay_port.to_be_bytes());
    recalc_checksums(pkt).then_some(meta)
}

/// NAT rewrite Leg 2 (Outbound local relay reply -> Original client):
/// Restores `src_ip = orig_dst.ip()` and `src_port = orig_dst.port()`, then recalculates checksums.
/// Caller flips `WinDivertAddress` direction to Inbound so the app transparently sees `orig_dst`.
pub fn rewrite_relay_reply_to_client(pkt: &mut [u8], orig_dst: SocketAddr) -> bool {
    let Some(meta) = inspect_packet(pkt) else {
        return false;
    };
    match (meta.is_ipv6, orig_dst.ip()) {
        (false, IpAddr::V4(v4)) => {
            pkt[12..16].copy_from_slice(&v4.octets());
        }
        (true, IpAddr::V6(v6)) => {
            pkt[8..24].copy_from_slice(&v6.octets());
        }
        _ => return false,
    }
    pkt[meta.l4_offset..meta.l4_offset + 2].copy_from_slice(&orig_dst.port().to_be_bytes());
    recalc_checksums(pkt)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flow_key_canonicalizes_ipv4_mapped_ipv6_peers() {
        // A v4 client accepted on a dual-stack Winsock socket is reported as ::ffff:a.b.c.d.
        let mapped: SocketAddr = "[::ffff:192.168.1.50]:55000".parse().unwrap();
        assert!(mapped.is_ipv6());
        let key = FlowKey::from_peer(6, mapped);
        assert!(!key.is_ipv6, "mapped v4 peer must share the v4 packet key");
        assert_eq!(key.src_port, 55000);
        assert_eq!(
            key,
            FlowKey {
                proto: 6,
                is_ipv6: false,
                src_port: 55000
            }
        );
        let v6: SocketAddr = "[2001:db8::2]:55000".parse().unwrap();
        assert!(FlowKey::from_peer(17, v6).is_ipv6);
    }

    #[test]
    fn port_decision_bitmap_handles_full_64k_space_and_clear() {
        let map = PortDecisionBitmap::new();
        assert_eq!(map.lookup(0, false), None);
        assert_eq!(map.lookup(443, false), None);
        assert_eq!(map.lookup(65535, false), None);

        map.mark_direct(443, false);
        map.mark_intercept(8080, false);
        map.mark_direct(65535, false);
        assert_eq!(map.lookup(443, false), Some(true));
        assert_eq!(map.lookup(8080, false), Some(false));
        assert_eq!(map.lookup(65535, false), Some(true));

        map.clear_port(443, false);
        assert_eq!(map.lookup(443, false), None);
        assert_eq!(map.lookup(8080, false), Some(false));

        map.clear_all();
        assert_eq!(map.lookup(8080, false), None);
        assert_eq!(map.lookup(65535, false), None);
    }

    #[test]
    fn port_decision_bitmap_separates_ipv4_and_ipv6_decisions() {
        let map = PortDecisionBitmap::new();
        map.mark_direct(443, false);
        assert_eq!(map.lookup(443, false), Some(true));
        assert_eq!(
            map.lookup(443, true),
            None,
            "v6 must not reuse a v4 decision"
        );

        map.mark_intercept(443, true);
        assert_eq!(map.lookup(443, false), Some(true));
        assert_eq!(map.lookup(443, true), Some(false));

        map.clear_port(443, false);
        assert_eq!(map.lookup(443, false), None);
        assert_eq!(map.lookup(443, true), Some(false));

        map.clear_all();
        assert_eq!(map.lookup(443, true), None);
    }

    #[test]
    fn divert_filter_excludes_impostor_and_dhcp_and_includes_relays() {
        let f = build_divert_filter(41001, 41002);
        assert!(f.contains("not impostor"));
        assert!(f.contains("udp.DstPort != 67"));
        assert!(f.contains("udp.DstPort != 547"));
        assert!(f.contains("tcp.SrcPort == 41001"));
        assert!(f.contains("udp.SrcPort == 41002"));
    }

    #[test]
    fn ipv4_tcp_nat_round_trip_rewrites_and_restores_valid_checksums() {
        // Outbound client SYN: 192.168.1.50:55000 -> 1.1.1.1:443
        let mut pkt = vec![0u8; 40];
        pkt[0] = 0x45;
        pkt[2..4].copy_from_slice(&40u16.to_be_bytes());
        pkt[8] = 64;
        pkt[9] = 6;
        pkt[12..16].copy_from_slice(&[192, 168, 1, 50]);
        pkt[16..20].copy_from_slice(&[1, 1, 1, 1]);
        pkt[20..22].copy_from_slice(&55000u16.to_be_bytes());
        pkt[22..24].copy_from_slice(&443u16.to_be_bytes());
        pkt[32] = 0x50;
        pkt[33] = 0x02;
        assert!(recalc_checksums(&mut pkt));

        let orig = rewrite_outbound_to_relay(&mut pkt, 49100).unwrap();
        assert_eq!(orig.src, SocketAddr::from(([192, 168, 1, 50], 55000)));
        assert_eq!(orig.dst, SocketAddr::from(([1, 1, 1, 1], 443)));

        let diverted = inspect_packet(&pkt).unwrap();
        assert_eq!(diverted.src, SocketAddr::from(([192, 168, 1, 50], 55000)));
        assert_eq!(diverted.dst, SocketAddr::from(([192, 168, 1, 50], 49100)));
        assert_eq!(
            rfc1071_checksum(0, &pkt[..20]),
            0,
            "IPv4 checksum must verify"
        );

        // Now simulate relay reply: 192.168.1.50:49100 -> 192.168.1.50:55000
        let mut reply = pkt.clone();
        reply[20..22].copy_from_slice(&49100u16.to_be_bytes());
        reply[22..24].copy_from_slice(&55000u16.to_be_bytes());
        assert!(rewrite_relay_reply_to_client(&mut reply, orig.dst));
        let final_meta = inspect_packet(&reply).unwrap();
        assert_eq!(final_meta.src, orig.dst);
        assert_eq!(final_meta.dst, orig.src);
        assert_eq!(rfc1071_checksum(0, &reply[..20]), 0);
    }

    #[test]
    fn ipv6_tcp_nat_round_trip_and_peer_verification() {
        let src_ip = Ipv6Addr::new(0x2001, 0xdb8, 0, 0, 0, 0, 0, 2);
        let dst_ip = Ipv6Addr::new(0x2606, 0x4700, 0x4700, 0, 0, 0, 0, 0x1111);
        let mut pkt = vec![0u8; 60];
        pkt[0] = 0x60;
        pkt[4..6].copy_from_slice(&20u16.to_be_bytes());
        pkt[6] = 6;
        pkt[7] = 64;
        pkt[8..24].copy_from_slice(&src_ip.octets());
        pkt[24..40].copy_from_slice(&dst_ip.octets());
        pkt[40..42].copy_from_slice(&60000u16.to_be_bytes());
        pkt[42..44].copy_from_slice(&443u16.to_be_bytes());
        pkt[52] = 0x50;
        assert!(recalc_checksums(&mut pkt));

        let orig = rewrite_outbound_to_relay(&mut pkt, 49200).unwrap();
        assert!(orig.is_ipv6);
        let diverted = inspect_packet(&pkt).unwrap();
        assert_eq!(diverted.dst, SocketAddr::new(IpAddr::V6(src_ip), 49200));

        assert!(relay_peer_matches(IpAddr::V6(src_ip), orig.src.ip()));
        assert!(!relay_peer_matches(IpAddr::V6(dst_ip), orig.src.ip()));
    }

    #[test]
    fn ipv6_udp_nat_round_trip_and_checksum() {
        // IPv6 UDP: 2001:db8::2:53000 -> 2606:4700::1111:443
        let src = Ipv6Addr::new(0x2001, 0xdb8, 0, 0, 0, 0, 0, 2);
        let dst = Ipv6Addr::new(0x2606, 0x4700, 0, 0, 0, 0, 0, 0x1111);
        let mut pkt = vec![0u8; 48]; // 40-byte IPv6 header + 8-byte UDP header
        pkt[0] = 0x60;
        pkt[4..6].copy_from_slice(&8u16.to_be_bytes());
        pkt[6] = 17; // UDP
        pkt[7] = 64;
        pkt[8..24].copy_from_slice(&src.octets());
        pkt[24..40].copy_from_slice(&dst.octets());
        pkt[40..42].copy_from_slice(&53000u16.to_be_bytes());
        pkt[42..44].copy_from_slice(&443u16.to_be_bytes());
        pkt[46..48].copy_from_slice(&8u16.to_be_bytes());
        assert!(recalc_checksums(&mut pkt));

        let orig = rewrite_outbound_to_relay(&mut pkt, 49300).unwrap();
        assert!(orig.is_ipv6);
        assert_eq!(orig.proto, 17);
        let diverted = inspect_packet(&pkt).unwrap();
        assert_eq!(diverted.dst, SocketAddr::new(IpAddr::V6(src), 49300));
        // Verify the rewritten UDP checksum against the pseudo-header. A
        // correct checksum yields 0 when the checksum field is included.
        let pseudo = {
            let mut sum = 0u32;
            for c in pkt[8..40].as_chunks::<2>().0 {
                sum += u32::from(u16::from_be_bytes(*c));
            }
            sum += 17 + 8;
            sum
        };
        assert_eq!(rfc1071_checksum(pseudo, &pkt[40..48]), 0);

        // Relay reply: src becomes the original IPv6 destination, port restored.
        let mut reply = pkt.clone();
        reply[40..42].copy_from_slice(&49300u16.to_be_bytes());
        reply[42..44].copy_from_slice(&53000u16.to_be_bytes());
        assert!(rewrite_relay_reply_to_client(&mut reply, orig.dst));
        let final_meta = inspect_packet(&reply).unwrap();
        assert_eq!(final_meta.src, orig.dst);
        assert_eq!(final_meta.dst, orig.src);
    }
}
