//! Pure-Rust ProxyBridge-style WinDivert packet NAT, RFC 1071 checksum
//! recalculator, lock-free 65536-port decision bitmap, and filter builder.
//!
//! Kept OS-independent so all NAT packet rewrites, checksum calculations,
//! peer verification, and lock-free port caching are verified headlessly.

use parking_lot::RwLock;
use proxyfilter_core::RuleAction;
use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::atomic::{AtomicI64, AtomicU32, AtomicU64, Ordering};
use std::time::{Duration, Instant};

/// Lock-free decision cache for 65536 ports per address family. Each port
/// stores a 2-bit atomic state (`0 = undecided`, `1 = direct`, `2 = intercept`)
/// in a single 32 KiB word array so `clear_direct()` can atomically clear only
/// `direct` entries without racing against concurrent `mark_intercept()` calls.
/// IPv4 and IPv6 occupy disjoint halves.
pub struct PortDecisionBitmap {
    states: Box<[AtomicU32; 8192]>,
}

const STATE_UNDECIDED: u32 = 0;
const STATE_DIRECT: u32 = 1;
const STATE_INTERCEPT: u32 = 2;

#[inline]
fn bitmap_slot(port: u16, is_ipv6: bool) -> (usize, u32) {
    let index = port as usize + if is_ipv6 { 65_536 } else { 0 };
    (index >> 4, ((index & 15) * 2) as u32)
}

impl Default for PortDecisionBitmap {
    fn default() -> Self {
        Self::new()
    }
}

impl PortDecisionBitmap {
    pub fn new() -> Self {
        Self {
            states: Box::new(std::array::from_fn(|_| AtomicU32::new(STATE_UNDECIDED))),
        }
    }

    #[inline]
    fn set_state(&self, port: u16, is_ipv6: bool, state: u32) {
        let (word, shift) = bitmap_slot(port, is_ipv6);
        let mask = 0b11u32 << shift;
        let bits = state << shift;
        let slot = &self.states[word];
        let mut cur = slot.load(Ordering::Acquire);
        loop {
            let next = (cur & !mask) | bits;
            if next == cur {
                break;
            }
            match slot.compare_exchange_weak(cur, next, Ordering::AcqRel, Ordering::Acquire) {
                Ok(_) => break,
                Err(actual) => cur = actual,
            }
        }
    }

    #[inline]
    pub fn lookup(&self, port: u16, is_ipv6: bool) -> Option<bool> {
        let (word, shift) = bitmap_slot(port, is_ipv6);
        match (self.states[word].load(Ordering::Acquire) >> shift) & 0b11 {
            STATE_DIRECT => Some(true),
            STATE_INTERCEPT => Some(false),
            _ => None,
        }
    }

    #[inline]
    pub fn mark_direct(&self, port: u16, is_ipv6: bool) {
        self.set_state(port, is_ipv6, STATE_DIRECT);
    }

    #[inline]
    pub fn mark_intercept(&self, port: u16, is_ipv6: bool) {
        self.set_state(port, is_ipv6, STATE_INTERCEPT);
    }

    #[inline]
    pub fn clear_port(&self, port: u16, is_ipv6: bool) {
        let (word, shift) = bitmap_slot(port, is_ipv6);
        self.states[word].fetch_and(!(0b11u32 << shift), Ordering::AcqRel);
    }

    pub fn clear_all(&self) {
        for word in self.states.iter() {
            word.store(STATE_UNDECIDED, Ordering::Release);
        }
    }

    /// Clear cached direct decisions on rule reload while keeping active
    /// intercepted TCP ports routed to the local relay until they close.
    pub fn clear_direct(&self) {
        for word in self.states.iter() {
            let mut cur = word.load(Ordering::Acquire);
            loop {
                let mut next = cur;
                for slot in 0..16 {
                    let shift = slot * 2;
                    if (cur >> shift) & 0b11 == STATE_DIRECT {
                        next &= !(0b11u32 << shift);
                    }
                }
                if next == cur {
                    break;
                }
                match word.compare_exchange_weak(cur, next, Ordering::AcqRel, Ordering::Acquire) {
                    Ok(_) => break,
                    Err(actual) => cur = actual,
                }
            }
        }
    }
}

/// Unresolved adaptive groups must fail closed just like explicit blocks,
/// matching every other data-plane engine.
pub fn action_fails_closed(action: &RuleAction) -> bool {
    matches!(action, RuleAction::Block | RuleAction::AdaptiveGroup { .. })
}

/// Active diverted TCP/UDP flow record keyed by `(proto, is_ipv6, client_src_port)`.
#[derive(Debug, Clone)]
pub struct DivertedFlow {
    pub orig_src: SocketAddr,
    pub orig_dst: SocketAddr,
    /// Host name read from the first datagrams of a UDP flow.
    pub host: Option<String>,
    /// The name decided the route, so a proxy connects to it, not to the address.
    pub named: bool,
    pub pid: u32,
    pub process_name: String,
    pub process_path: String,
    pub rule_name: String,
    pub rule_source: proxyfilter_core::RuleSource,
    pub action: RuleAction,
    pub via_nic: Option<String>,
    pub nic_missing_policy: proxyfilter_core::NicMissingPolicy,
    pub created_at: Instant,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FlowKey {
    pub proto: u8,
    pub is_ipv6: bool,
    pub src_ip: IpAddr,
    pub src_port: u16,
}

impl FlowKey {
    /// Build a relay-side flow key from an accepted peer address.
    ///
    /// Dual-stack Winsock sockets can report IPv4 peers as IPv4-mapped IPv6
    /// (`::ffff:a.b.c.d`). `SocketAddr::is_ipv6()` stays true for those, so
    /// the packet-side key (built from the real IP header version) would never
    /// match. Canonicalizing first keeps both sides on the same address family
    /// and distinguishes different local interfaces sharing an ephemeral port.
    pub fn from_peer(proto: u8, peer: SocketAddr) -> Self {
        let src_ip = peer.ip().to_canonical();
        Self {
            proto,
            is_ipv6: src_ip.is_ipv6(),
            src_ip,
            src_port: peer.port(),
        }
    }
}

/// Four-tuple key for diverted UDP sessions so one unconnected client socket
/// talking to multiple destinations never cross-wires payloads or replies.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct UdpFlowKey {
    pub src: SocketAddr,
    pub dst: SocketAddr,
}

impl UdpFlowKey {
    pub fn new(src: SocketAddr, dst: SocketAddr) -> Self {
        Self {
            src: SocketAddr::new(src.ip().to_canonical(), src.port()),
            dst: SocketAddr::new(dst.ip().to_canonical(), dst.port()),
        }
    }
}

/// Grace period to retain a closed TCP NAT entry so the local relay's final
/// FIN/RST can still be rewritten on Leg 2 before the entry is reaped.
pub const CLOSED_FLOW_GRACE: Duration = Duration::from_secs(5);

struct FlowEntry {
    id: u64,
    flow: DivertedFlow,
    last_active_ms: AtomicI64,
    active: bool,
    closed_at: Option<Instant>,
}

/// Concurrent NAT flow map connecting packet-level WinDivert rewrites to local relay sockets.
pub struct DivertedFlowTable {
    epoch: Instant,
    next_id: AtomicU64,
    entries: RwLock<HashMap<FlowKey, FlowEntry>>,
}

impl Default for DivertedFlowTable {
    fn default() -> Self {
        Self::new()
    }
}

impl DivertedFlowTable {
    pub fn new() -> Self {
        Self {
            epoch: Instant::now(),
            next_id: AtomicU64::new(1),
            entries: RwLock::new(HashMap::new()),
        }
    }

    #[inline]
    fn now_ms(&self) -> i64 {
        self.epoch.elapsed().as_millis().min(i64::MAX as u128) as i64
    }

    #[inline]
    fn instant_to_ms(&self, at: Instant) -> i64 {
        if let Some(d) = at.checked_duration_since(self.epoch) {
            d.as_millis().min(i64::MAX as u128) as i64
        } else {
            -(self
                .epoch
                .saturating_duration_since(at)
                .as_millis()
                .min(i64::MAX as u128) as i64)
        }
    }

    #[inline]
    fn refresh_if_stale(slot: &AtomicI64, now_ms: i64) {
        if now_ms.saturating_sub(slot.load(Ordering::Relaxed)) > 1_000 {
            slot.store(now_ms, Ordering::Relaxed);
        }
    }

    pub fn insert(&self, key: FlowKey, flow: DivertedFlow) -> u64 {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let last_active_ms = AtomicI64::new(self.instant_to_ms(flow.created_at));
        self.entries.write().insert(
            key,
            FlowEntry {
                id,
                flow,
                last_active_ms,
                active: false,
                closed_at: None,
            },
        );
        id
    }

    pub fn get(&self, key: &FlowKey) -> Option<DivertedFlow> {
        self.entries.read().get(key).map(|entry| entry.flow.clone())
    }

    /// Hot-path Leg 2 lookup: read lock only, zero heap allocation, and
    /// throttled atomic timestamp refresh (at most once per second).
    pub fn orig_dst_and_touch(&self, key: &FlowKey) -> Option<SocketAddr> {
        let guard = self.entries.read();
        let entry = guard.get(key)?;
        Self::refresh_if_stale(&entry.last_active_ms, self.now_ms());
        Some(entry.flow.orig_dst)
    }

    /// Look up a NAT entry and refresh its activity timestamp (used on Leg 2 replies).
    #[cfg_attr(windows, allow(dead_code))]
    pub fn get_and_touch(&self, key: &FlowKey) -> Option<DivertedFlow> {
        let guard = self.entries.read();
        let entry = guard.get(key)?;
        Self::refresh_if_stale(&entry.last_active_ms, self.now_ms());
        Some(entry.flow.clone())
    }

    /// Refresh a flow's activity timestamp when subsequent outbound packets pass through Leg 1.
    pub fn touch(&self, key: &FlowKey) {
        if let Some(entry) = self.entries.read().get(key) {
            Self::refresh_if_stale(&entry.last_active_ms, self.now_ms());
        }
    }

    /// Pin an entry as actively relayed so periodic pruning will not drop long-lived sessions.
    #[cfg_attr(not(windows), allow(dead_code))]
    pub fn mark_active(&self, key: &FlowKey) -> Option<(u64, DivertedFlow)> {
        self.mark_active_if(key, |_| true)
    }

    /// Pin an entry only when `pred` accepts its flow metadata so a mismatched
    /// local peer can never mutate or close another flow's NAT state.
    pub fn mark_active_if(
        &self,
        key: &FlowKey,
        pred: impl FnOnce(&DivertedFlow) -> bool,
    ) -> Option<(u64, DivertedFlow)> {
        let mut guard = self.entries.write();
        let entry = guard.get_mut(key)?;
        if !pred(&entry.flow) {
            return None;
        }
        entry.active = true;
        entry.closed_at = None;
        entry.last_active_ms.store(self.now_ms(), Ordering::Relaxed);
        Some((entry.id, entry.flow.clone()))
    }

    /// Transition an actively relayed flow into its short FIN/RST grace window.
    /// Ignores stale task IDs if the source port has already been reused.
    pub fn mark_closed(&self, key: &FlowKey, id: u64) {
        let mut guard = self.entries.write();
        if let Some(entry) = guard.get_mut(key) {
            if entry.id == id {
                entry.active = false;
                entry.closed_at = Some(Instant::now());
                entry.last_active_ms.store(self.now_ms(), Ordering::Relaxed);
            }
        }
    }

    pub fn remove(&self, key: &FlowKey) -> Option<DivertedFlow> {
        self.entries.write().remove(key).map(|entry| entry.flow)
    }

    pub fn len(&self) -> usize {
        self.entries.read().len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.read().is_empty()
    }

    pub fn prune_older_than(&self, max_age: Duration) {
        self.prune_with_grace(max_age, CLOSED_FLOW_GRACE);
    }

    pub fn prune_with_grace(&self, idle_max: Duration, closed_grace: Duration) {
        let now_ms = self.now_ms();
        let idle_ms = idle_max.as_millis().min(i64::MAX as u128) as i64;
        self.entries.write().retain(|_, entry| {
            if entry.active {
                return true;
            }
            match entry.closed_at {
                Some(closed_at) => closed_at.elapsed() < closed_grace,
                None => {
                    now_ms.saturating_sub(entry.last_active_ms.load(Ordering::Relaxed)) < idle_ms
                }
            }
        });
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
/// - Leaves `127.0.0.0/8` and `::1` in the kernel: they are never diverted, and
///   a local upstream or relay would otherwise cross user space for nothing.
///
/// WinDivert's `tcp.*`/`udp.*` port fields apply to both IPv4 and IPv6 packets,
/// so the filter needs no family qualifier for the dual-stack relays.
pub fn build_divert_filter(tcp_relay_port: u16, udp_relay_port: u16) -> String {
    let pf_loop = if std::env::var_os("PF_WD_OLDFILTER").is_some()
        || std::env::var_os("PF_WD_ALL").is_some()
    {
        ""
    } else {
        " and (ip.DstAddr < 127.0.0.0 or ip.DstAddr > 127.255.255.255 or ipv6.DstAddr != ::1)"
    };
    format!(
        "not impostor and outbound and (\
         (tcp and (tcp.DstPort != 0 or tcp.SrcPort == {tcp_relay_port})) or \
         (udp and udp.DstPort != 67 and udp.DstPort != 68 and udp.DstPort != 546 and udp.DstPort != 547 \
          and (udp.DstPort != 0 or udp.SrcPort == {udp_relay_port}))\
        ){pf_loop}"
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

/// Length of the first of several IP packets laid back to back, read from its
/// header; `None` when the header does not describe a packet that fits.
pub fn ip_packet_len(bytes: &[u8]) -> Option<usize> {
    let field = |at: usize| Some(u16::from_be_bytes([*bytes.get(at)?, *bytes.get(at + 1)?]));
    let len = match bytes.first()? >> 4 {
        4 => usize::from(field(2)?),
        6 => 40 + usize::from(field(4)?),
        _ => return None,
    };
    (len >= 20 && len <= bytes.len()).then_some(len)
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
            // Ignore IPv4 fragments (MF or non-zero fragment offset) so payload
            // bytes are never parsed, rewritten, or checksummed as L4 headers.
            let frag = u16::from_be_bytes([pkt[6], pkt[7]]) & 0x3FFF;
            if frag != 0 {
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

#[inline]
pub(crate) fn fold16(mut sum: u32) -> u16 {
    while (sum >> 16) != 0 {
        sum = (sum & 0xFFFF) + (sum >> 16);
    }
    sum as u16
}

/// RFC 1624 Eq. (3) incremental one's-complement checksum update for one 16-bit word.
#[inline]
pub(crate) fn csum_update_u16(csum: u16, old: u16, new: u16) -> u16 {
    !fold16(u32::from(!csum) + u32::from(!old) + u32::from(new))
}

/// RFC 1624 Eq. (3) incremental checksum update over equal-length even-byte slices.
#[inline]
pub(crate) fn csum_update_bytes(csum: u16, old: &[u8], new: &[u8]) -> u16 {
    debug_assert_eq!(old.len(), new.len());
    debug_assert!(old.len().is_multiple_of(2));
    let mut sum = u32::from(!csum);
    for (o, n) in old.as_chunks::<2>().0.iter().zip(new.as_chunks::<2>().0) {
        sum += u32::from(!u16::from_be_bytes(*o));
        sum += u32::from(u16::from_be_bytes(*n));
    }
    !fold16(sum)
}

/// Apply an RFC 1624 diff `(ip_old -> ip_new)` and `(port_old -> port_new)` to
/// an IPv4/IPv6 header and its L4 TCP/UDP checksum in O(1) time.
#[inline]
pub(crate) fn patch_csum_addr_port(
    pkt: &mut [u8],
    meta: &PacketMeta,
    ip_old: &[u8],
    ip_new: &[u8],
    port_old: u16,
    port_new: u16,
) {
    if !meta.is_ipv6 {
        let ip_csum = u16::from_be_bytes([pkt[10], pkt[11]]);
        let next = csum_update_bytes(ip_csum, ip_old, ip_new);
        pkt[10..12].copy_from_slice(&next.to_be_bytes());
    }
    let l4_off = match meta.proto {
        6 => meta.l4_offset + 16,
        17 => meta.l4_offset + 6,
        _ => return,
    };
    let old_l4 = u16::from_be_bytes([pkt[l4_off], pkt[l4_off + 1]]);
    if meta.proto == 17 && !meta.is_ipv6 && old_l4 == 0 {
        return; // IPv4 UDP checksum disabled.
    }
    let mut next = csum_update_bytes(old_l4, ip_old, ip_new);
    if port_old != port_new {
        next = csum_update_u16(next, port_old, port_new);
    }
    if meta.proto == 17 && next == 0 {
        next = 0xFFFF;
    }
    pkt[l4_off..l4_off + 2].copy_from_slice(&next.to_be_bytes());
}

/// Unrolled 64-bit RFC 1071 checksum accumulator (4× speedup over 16-bit loop).
pub(crate) fn rfc1071_checksum(sum: u32, data: &[u8]) -> u16 {
    let mut acc = u64::from(sum);
    let (chunks, rem) = data.as_chunks::<8>();
    for c in chunks {
        let w = u64::from_be_bytes(*c);
        acc += (w >> 48) + ((w >> 32) & 0xFFFF) + ((w >> 16) & 0xFFFF) + (w & 0xFFFF);
    }
    let (pairs, tail) = rem.as_chunks::<2>();
    for c in pairs {
        acc += u64::from(u16::from_be_bytes(*c));
    }
    if let Some(&b) = tail.first() {
        acc += u64::from(b) << 8;
    }
    while (acc >> 16) != 0 {
        acc = (acc & 0xFFFF) + (acc >> 16);
    }
    !(acc as u16)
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
/// Sets `dst_ip = src_ip` and `dst_port = relay_port`, then updates checksums.
/// When `checksums_valid` is true, updates checksums in O(1) via RFC 1624.
pub fn rewrite_outbound_to_relay(pkt: &mut [u8], relay_port: u16) -> Option<PacketMeta> {
    rewrite_outbound_to_relay_with(pkt, relay_port, false)
}

/// Variant of [`rewrite_outbound_to_relay`] that uses RFC 1624 incremental
/// checksums when the incoming packet already carries valid checksums.
pub fn rewrite_outbound_to_relay_with(
    pkt: &mut [u8],
    relay_port: u16,
    checksums_valid: bool,
) -> Option<PacketMeta> {
    let meta = inspect_packet(pkt)?;
    let old_port = meta.dst.port();
    if !meta.is_ipv6 {
        let old_dst = [pkt[16], pkt[17], pkt[18], pkt[19]];
        let new_dst = [pkt[12], pkt[13], pkt[14], pkt[15]];
        pkt[16..20].copy_from_slice(&new_dst);
        pkt[meta.l4_offset + 2..meta.l4_offset + 4].copy_from_slice(&relay_port.to_be_bytes());
        if checksums_valid {
            patch_csum_addr_port(pkt, &meta, &old_dst, &new_dst, old_port, relay_port);
            return Some(meta);
        }
    } else {
        let mut old_dst = [0u8; 16];
        let mut new_dst = [0u8; 16];
        old_dst.copy_from_slice(&pkt[24..40]);
        new_dst.copy_from_slice(&pkt[8..24]);
        pkt[24..40].copy_from_slice(&new_dst);
        pkt[meta.l4_offset + 2..meta.l4_offset + 4].copy_from_slice(&relay_port.to_be_bytes());
        if checksums_valid {
            patch_csum_addr_port(pkt, &meta, &old_dst, &new_dst, old_port, relay_port);
            return Some(meta);
        }
    }
    recalc_checksums(pkt).then_some(meta)
}

/// Exchange the source and destination addresses; checksums are not updated.
pub fn swap_addresses(pkt: &mut [u8]) -> bool {
    let Some(meta) = inspect_packet(pkt) else {
        return false;
    };
    let (at, len) = if meta.is_ipv6 { (8, 16) } else { (12, 4) };
    let (src, dst) = pkt[at..at + 2 * len].split_at_mut(len);
    src.swap_with_slice(dst);
    true
}

/// NAT rewrite Leg 2 (Outbound local relay reply -> Original client):
/// Restores `src_ip = orig_dst.ip()` and `src_port = orig_dst.port()`, then recalculates checksums.
/// Caller flips `WinDivertAddress` direction to Inbound so the app transparently sees `orig_dst`.
pub fn rewrite_relay_reply_to_client(pkt: &mut [u8], orig_dst: SocketAddr) -> bool {
    rewrite_relay_reply_to_client_with(pkt, orig_dst, false)
}

/// Variant of [`rewrite_relay_reply_to_client`] that uses RFC 1624 incremental
/// checksums when the incoming packet already carries valid checksums.
pub fn rewrite_relay_reply_to_client_with(
    pkt: &mut [u8],
    orig_dst: SocketAddr,
    checksums_valid: bool,
) -> bool {
    let Some(meta) = inspect_packet(pkt) else {
        return false;
    };
    let old_port = meta.src.port();
    let new_port = orig_dst.port();
    match (meta.is_ipv6, orig_dst.ip()) {
        (false, IpAddr::V4(v4)) => {
            let old_src = [pkt[12], pkt[13], pkt[14], pkt[15]];
            let new_src = v4.octets();
            pkt[12..16].copy_from_slice(&new_src);
            pkt[meta.l4_offset..meta.l4_offset + 2].copy_from_slice(&new_port.to_be_bytes());
            if checksums_valid {
                patch_csum_addr_port(pkt, &meta, &old_src, &new_src, old_port, new_port);
                return true;
            }
        }
        (true, IpAddr::V6(v6)) => {
            let mut old_src = [0u8; 16];
            old_src.copy_from_slice(&pkt[8..24]);
            let new_src = v6.octets();
            pkt[8..24].copy_from_slice(&new_src);
            pkt[meta.l4_offset..meta.l4_offset + 2].copy_from_slice(&new_port.to_be_bytes());
            if checksums_valid {
                patch_csum_addr_port(pkt, &meta, &old_src, &new_src, old_port, new_port);
                return true;
            }
        }
        _ => return false,
    }
    recalc_checksums(pkt)
}

/// Leg 1 as [`rewrite_outbound_to_relay`], or with `reflect` so that the relay
/// sees the connection come from the address the app was calling and answers
/// there: what a driver below the IP stack needs to see the replies.
pub fn redirect_to_relay(pkt: &mut [u8], relay_port: u16, reflect: bool) -> Option<PacketMeta> {
    redirect_to_relay_with(pkt, relay_port, reflect, false)
}

/// Variant of [`redirect_to_relay`] with optional O(1) RFC 1624 checksum update.
pub fn redirect_to_relay_with(
    pkt: &mut [u8],
    relay_port: u16,
    reflect: bool,
    checksums_valid: bool,
) -> Option<PacketMeta> {
    if !reflect {
        return rewrite_outbound_to_relay_with(pkt, relay_port, checksums_valid);
    }
    let meta = inspect_packet(pkt)?;
    swap_addresses(pkt);
    pkt[meta.l4_offset + 2..meta.l4_offset + 4].copy_from_slice(&relay_port.to_be_bytes());
    recalc_checksums(pkt).then_some(meta)
}

/// Leg 2 for either form of Leg 1.
pub fn restore_relay_reply(pkt: &mut [u8], orig_dst: SocketAddr, reflect: bool) -> bool {
    restore_relay_reply_with(pkt, orig_dst, reflect, false)
}

/// Variant of [`restore_relay_reply`] with optional O(1) RFC 1624 checksum update.
pub fn restore_relay_reply_with(
    pkt: &mut [u8],
    orig_dst: SocketAddr,
    reflect: bool,
    checksums_valid: bool,
) -> bool {
    if !reflect {
        return rewrite_relay_reply_to_client_with(pkt, orig_dst, checksums_valid);
    }
    // A reflected reply is addressed to `orig_dst`; turned round first, it is
    // addressed to this machine like any other.
    swap_addresses(pkt) && rewrite_relay_reply_to_client(pkt, orig_dst)
}

/// Build a complete IPv4 or IPv6 UDP reply packet (`src -> dst`) with valid
/// header and transport checksums for direct WinDivert inbound injection.
pub fn build_udp_reply_packet(src: SocketAddr, dst: SocketAddr, payload: &[u8]) -> Option<Vec<u8>> {
    let src_ip = src.ip().to_canonical();
    let dst_ip = dst.ip().to_canonical();
    match (src_ip, dst_ip) {
        (IpAddr::V4(s4), IpAddr::V4(d4)) => {
            let udp_len = 8usize.checked_add(payload.len())?;
            let total_len = 20usize.checked_add(udp_len)?;
            if total_len > u16::MAX as usize {
                return None;
            }
            let mut pkt = vec![0u8; total_len];
            pkt[0] = 0x45;
            pkt[2..4].copy_from_slice(&(total_len as u16).to_be_bytes());
            pkt[8] = 64;
            pkt[9] = 17;
            pkt[12..16].copy_from_slice(&s4.octets());
            pkt[16..20].copy_from_slice(&d4.octets());
            pkt[20..22].copy_from_slice(&src.port().to_be_bytes());
            pkt[22..24].copy_from_slice(&dst.port().to_be_bytes());
            pkt[24..26].copy_from_slice(&(udp_len as u16).to_be_bytes());
            pkt[28..].copy_from_slice(payload);
            recalc_checksums(&mut pkt).then_some(pkt)
        }
        (IpAddr::V6(s6), IpAddr::V6(d6)) => {
            let udp_len = 8usize.checked_add(payload.len())?;
            if udp_len > u16::MAX as usize {
                return None;
            }
            let mut pkt = vec![0u8; 40 + udp_len];
            pkt[0] = 0x60;
            pkt[4..6].copy_from_slice(&(udp_len as u16).to_be_bytes());
            pkt[6] = 17;
            pkt[7] = 64;
            pkt[8..24].copy_from_slice(&s6.octets());
            pkt[24..40].copy_from_slice(&d6.octets());
            pkt[40..42].copy_from_slice(&src.port().to_be_bytes());
            pkt[42..44].copy_from_slice(&dst.port().to_be_bytes());
            pkt[44..46].copy_from_slice(&(udp_len as u16).to_be_bytes());
            pkt[48..].copy_from_slice(payload);
            recalc_checksums(&mut pkt).then_some(pkt)
        }
        _ => None,
    }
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
                src_ip: IpAddr::V4(Ipv4Addr::new(192, 168, 1, 50)),
                src_port: 55000
            }
        );
        let other_nic: SocketAddr = "10.0.0.2:55000".parse().unwrap();
        assert_ne!(key, FlowKey::from_peer(6, other_nic));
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
        assert!(f.ends_with(
            "and (ip.DstAddr < 127.0.0.0 or ip.DstAddr > 127.255.255.255 or ipv6.DstAddr != ::1)"
        ));
    }

    #[test]
    fn a_batch_is_split_by_the_lengths_in_its_ip_headers() {
        let mut v4 = vec![0u8; 28];
        v4[0] = 0x45;
        v4[2..4].copy_from_slice(&28u16.to_be_bytes());
        let mut v6 = vec![0u8; 48];
        v6[0] = 0x60;
        v6[4..6].copy_from_slice(&8u16.to_be_bytes());
        let both = [v4.clone(), v6.clone()].concat();
        assert_eq!(ip_packet_len(&both), Some(28));
        assert_eq!(ip_packet_len(&both[28..]), Some(48));
        assert_eq!(ip_packet_len(&v6[..40]), None);
        assert_eq!(ip_packet_len(&[0x45, 0, 0, 0]), None);
        assert_eq!(ip_packet_len(&[0x10; 20]), None);
        assert_eq!(ip_packet_len(&[]), None);
    }

    #[test]
    fn incremental_checksum_matches_full_recalc_across_v4_v6_tcp_udp_and_odd_payloads() {
        for payload_len in [0usize, 1, 7, 1460] {
            let payload: Vec<u8> = (0..payload_len).map(|i| (i * 37 + 13) as u8).collect();
            // IPv4 TCP
            let mut v4 = vec![0u8; 40 + payload_len];
            v4[0] = 0x45;
            let total = v4.len() as u16;
            v4[2..4].copy_from_slice(&total.to_be_bytes());
            v4[8] = 64;
            v4[9] = 6;
            v4[12..16].copy_from_slice(&[192, 168, 1, 50]);
            v4[16..20].copy_from_slice(&[198, 51, 100, 7]);
            v4[20..22].copy_from_slice(&55000u16.to_be_bytes());
            v4[22..24].copy_from_slice(&443u16.to_be_bytes());
            v4[32] = 0x50;
            v4[33] = 0x18;
            v4[40..].copy_from_slice(&payload);
            assert!(recalc_checksums(&mut v4));

            let mut inc = v4.clone();
            let mut full = v4.clone();
            assert!(rewrite_outbound_to_relay_with(&mut inc, 49100, true).is_some());
            assert!(rewrite_outbound_to_relay_with(&mut full, 49100, false).is_some());
            assert_eq!(inc, full, "v4 TCP leg1 len={payload_len}");

            let dst4: SocketAddr = "203.0.113.9:8443".parse().unwrap();
            let mut inc2 = inc.clone();
            let mut full2 = inc.clone();
            assert!(rewrite_relay_reply_to_client_with(&mut inc2, dst4, true));
            assert!(rewrite_relay_reply_to_client_with(&mut full2, dst4, false));
            assert_eq!(inc2, full2, "v4 TCP leg2 len={payload_len}");

            // IPv4 UDP
            let mut u4 = build_udp_reply_packet(
                "192.168.1.50:53000".parse().unwrap(),
                "198.51.100.7:443".parse().unwrap(),
                &payload,
            )
            .unwrap();
            let mut uinc = u4.clone();
            let mut ufull = u4.clone();
            assert!(rewrite_outbound_to_relay_with(&mut uinc, 49200, true).is_some());
            assert!(rewrite_outbound_to_relay_with(&mut ufull, 49200, false).is_some());
            assert_eq!(uinc, ufull, "v4 UDP leg1 len={payload_len}");
            // Disabled IPv4 UDP checksum (0x0000) stays disabled.
            u4[26..28].copy_from_slice(&[0, 0]);
            assert!(rewrite_outbound_to_relay_with(&mut u4, 49200, true).is_some());
            assert_eq!(&u4[26..28], &[0, 0]);

            // IPv6 TCP
            let s6 = Ipv6Addr::new(0x2001, 0xdb8, 0, 0, 0, 0, 0, 2);
            let d6 = Ipv6Addr::new(0x2606, 0x4700, 0x4700, 0, 0, 0, 0, 0x1111);
            let mut v6 = vec![0u8; 60 + payload_len];
            v6[0] = 0x60;
            v6[4..6].copy_from_slice(&((20 + payload_len) as u16).to_be_bytes());
            v6[6] = 6;
            v6[7] = 64;
            v6[8..24].copy_from_slice(&s6.octets());
            v6[24..40].copy_from_slice(&d6.octets());
            v6[40..42].copy_from_slice(&60000u16.to_be_bytes());
            v6[42..44].copy_from_slice(&443u16.to_be_bytes());
            v6[52] = 0x50;
            v6[60..].copy_from_slice(&payload);
            assert!(recalc_checksums(&mut v6));
            let mut i6 = v6.clone();
            let mut f6 = v6.clone();
            assert!(rewrite_outbound_to_relay_with(&mut i6, 49300, true).is_some());
            assert!(rewrite_outbound_to_relay_with(&mut f6, 49300, false).is_some());
            assert_eq!(i6, f6, "v6 TCP leg1 len={payload_len}");
            let dst6: SocketAddr = "[2001:db8:1::9]:9443".parse().unwrap();
            let mut i6b = i6.clone();
            let mut f6b = i6.clone();
            assert!(rewrite_relay_reply_to_client_with(&mut i6b, dst6, true));
            assert!(rewrite_relay_reply_to_client_with(&mut f6b, dst6, false));
            assert_eq!(i6b, f6b, "v6 TCP leg2 len={payload_len}");
        }
    }

    #[test]
    fn orig_dst_and_touch_reads_destination_without_write_lock() {
        let table = DivertedFlowTable::new();
        let key = FlowKey {
            proto: 6,
            is_ipv6: false,
            src_ip: IpAddr::V4(Ipv4Addr::new(10, 0, 0, 2)),
            src_port: 50000,
        };
        let src: SocketAddr = "10.0.0.2:50000".parse().unwrap();
        let dst: SocketAddr = "198.51.100.7:443".parse().unwrap();
        table.insert(key, dummy_flow(src, dst, Instant::now()));
        assert_eq!(table.orig_dst_and_touch(&key), Some(dst));
        table.touch(&key);
        let missing = FlowKey {
            src_port: 50001,
            ..key
        };
        assert_eq!(table.orig_dst_and_touch(&missing), None);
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

    fn dummy_flow(src: SocketAddr, dst: SocketAddr, created_at: Instant) -> DivertedFlow {
        DivertedFlow {
            orig_src: src,
            orig_dst: dst,
            host: None,
            named: false,
            pid: 42,
            process_name: "app.exe".into(),
            process_path: "C:\\app.exe".into(),
            rule_name: "rule".into(),
            rule_source: proxyfilter_core::RuleSource::User,
            action: RuleAction::Proxy("p1".into()),
            via_nic: None,
            nic_missing_policy: proxyfilter_core::NicMissingPolicy::Block,
            created_at,
        }
    }

    #[test]
    fn adaptive_group_action_fails_closed() {
        assert!(action_fails_closed(&RuleAction::Block));
        assert!(action_fails_closed(&RuleAction::AdaptiveGroup {
            candidates: vec!["n1".into()],
            fallback_direct: false,
            max_latency_ms: 500,
        }));
        assert!(!action_fails_closed(&RuleAction::Direct));
        assert!(!action_fails_closed(&RuleAction::Proxy("n1".into())));
    }

    #[test]
    fn flow_table_keeps_active_long_lived_flows_and_closed_grace_window() {
        let table = DivertedFlowTable::new();
        let key = FlowKey {
            proto: 6,
            is_ipv6: false,
            src_ip: IpAddr::V4(Ipv4Addr::new(192, 168, 1, 50)),
            src_port: 54321,
        };
        let old_time = Instant::now() - Duration::from_secs(600);
        let src: SocketAddr = "192.168.1.50:54321".parse().unwrap();
        let dst: SocketAddr = "1.1.1.1:443".parse().unwrap();
        let id = table.insert(key, dummy_flow(src, dst, old_time));

        // Active relayed TCP flows must survive pruning well past 300 seconds.
        let (active_id, _) = table.mark_active(&key).unwrap();
        assert_eq!(active_id, id);
        table.prune_with_grace(Duration::from_secs(300), Duration::from_secs(5));
        assert!(
            table.get(&key).is_some(),
            "active flow must never be pruned"
        );

        // Closing transitions into a short grace window for Leg 2 FIN/RST delivery.
        table.mark_closed(&key, active_id);
        table.prune_with_grace(Duration::from_secs(300), Duration::from_secs(5));
        assert!(
            table.get(&key).is_some(),
            "closed flow must remain available during grace window"
        );

        // Once the grace window expires, the closed entry is reaped.
        table.prune_with_grace(Duration::from_secs(300), Duration::ZERO);
        assert!(table.get(&key).is_none());

        // Stale close ID from an earlier generation must not close a reused port.
        let id2 = table.insert(key, dummy_flow(src, dst, Instant::now()));
        assert!(table.mark_active_if(&key, |_| false).is_none());
        let (active_id2, _) = table.mark_active(&key).unwrap();
        assert_eq!(active_id2, id2);
        // Rejected peer must leave the active flow pinned and untouched.
        assert!(table.mark_active_if(&key, |_| false).is_none());
        table.prune_with_grace(Duration::ZERO, Duration::ZERO);
        assert!(
            table.get(&key).is_some(),
            "rejected peer must not unpin or close an active flow"
        );
        table.mark_closed(&key, active_id);
        table.prune_with_grace(Duration::ZERO, Duration::ZERO);
        assert!(
            table.get(&key).is_some(),
            "stale flow id must not close a reused port's active flow"
        );
    }

    #[test]
    fn clear_direct_preserves_active_intercepted_ports() {
        let map = PortDecisionBitmap::new();
        map.mark_direct(1000, false);
        map.mark_intercept(2000, false);
        map.mark_direct(3000, true);
        map.mark_intercept(4000, true);

        map.clear_direct();

        assert_eq!(map.lookup(1000, false), None);
        assert_eq!(map.lookup(2000, false), Some(false));
        assert_eq!(map.lookup(3000, true), None);
        assert_eq!(map.lookup(4000, true), Some(false));
    }

    #[test]
    fn udp_flow_key_separates_destinations_and_builds_valid_reply_packets() {
        let src: SocketAddr = "192.168.1.50:53000".parse().unwrap();
        let d1: SocketAddr = "1.1.1.1:53".parse().unwrap();
        let d2: SocketAddr = "8.8.8.8:53".parse().unwrap();
        assert_ne!(UdpFlowKey::new(src, d1), UdpFlowKey::new(src, d2));

        let payload = b"hello-udp";
        let v4_pkt = build_udp_reply_packet(d1, src, payload).unwrap();
        let meta = inspect_packet(&v4_pkt).unwrap();
        assert_eq!(meta.proto, 17);
        assert_eq!(meta.src, d1);
        assert_eq!(meta.dst, src);
        assert_eq!(&v4_pkt[meta.l4_offset + 8..meta.total_len], payload);
        assert_eq!(rfc1071_checksum(0, &v4_pkt[..20]), 0);

        let src6: SocketAddr = "[2001:db8::2]:53000".parse().unwrap();
        let dst6: SocketAddr = "[2606:4700:4700::1111]:443".parse().unwrap();
        let v6_pkt = build_udp_reply_packet(dst6, src6, payload).unwrap();
        let meta6 = inspect_packet(&v6_pkt).unwrap();
        assert!(meta6.is_ipv6);
        assert_eq!(meta6.proto, 17);
        assert_eq!(meta6.src, dst6);
        assert_eq!(meta6.dst, src6);
        assert_eq!(&v6_pkt[meta6.l4_offset + 8..meta6.total_len], payload);

        // Family mismatch must be rejected cleanly.
        assert!(build_udp_reply_packet(d1, src6, payload).is_none());
    }

    #[test]
    fn ipv4_fragments_are_ignored_instead_of_parsed_as_l4() {
        let src: SocketAddr = "192.168.1.50:53000".parse().unwrap();
        let dst: SocketAddr = "1.1.1.1:53".parse().unwrap();
        let mut pkt = build_udp_reply_packet(dst, src, b"hello-udp").unwrap();
        assert!(inspect_packet(&pkt).is_some());
        pkt[6] = 0x20;
        pkt[7] = 0x00;
        assert!(inspect_packet(&pkt).is_none());
        pkt[6] = 0x00;
        pkt[7] = 0x01;
        assert!(inspect_packet(&pkt).is_none());
    }

    #[test]
    fn a_reflected_connection_looks_to_both_ends_like_the_real_one() {
        let app: SocketAddr = "192.0.2.10:50000".parse().unwrap();
        let site: SocketAddr = "203.0.113.7:443".parse().unwrap();
        let syn = |from: SocketAddr, to: SocketAddr| {
            let mut pkt = build_udp_reply_packet(from, to, &[0; 12]).unwrap();
            pkt[9] = 6;
            pkt[32] = 0x50;
            pkt[33] = 0x02;
            assert!(recalc_checksums(&mut pkt));
            pkt
        };
        let mut pkt = syn(app, site);
        redirect_to_relay(&mut pkt, 41000, true).unwrap();
        let meta = inspect_packet(&pkt).unwrap();
        assert_eq!(meta.src, SocketAddr::new(site.ip(), app.port()));
        assert_eq!(meta.dst, SocketAddr::new(app.ip(), 41000));

        let relay = SocketAddr::new(app.ip(), 41000);
        let mut reply = syn(relay, SocketAddr::new(site.ip(), app.port()));
        assert!(restore_relay_reply(&mut reply, site, true));
        let meta = inspect_packet(&reply).unwrap();
        assert_eq!((meta.src, meta.dst), (site, app));
    }
}
