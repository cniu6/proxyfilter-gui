//! User-space IPv4/IPv6 TCP+UDP packet stack powered by `smoltcp 0.14`.
//!
//! Operates over any `TunDevice` (`WintunDevice`, `UnixTunDevice`, or
//! `MockTunDevice`), enforces `RuleEngine`, `LoopGuard`, `DnsAndLeakConfig`,
//! and `AdvancedProtectionConfig`, relays allowed flows to direct sockets,
//! pinned NICs, or HTTP/SOCKS5 upstreams, and accounts telemetry live.

use super::buffer::{self, AdaptiveStagingBuffer, ResolvedTunBuffer, TunBufferStats};
use super::device::{OutboundGuard, TunConfig, TunDevice, Waker};
use super::eim::{
    self, EimCommand, EimOutboundPacket, EimReplySink, EimTransportConfig, EimTransportHandle,
    EimTransportKey, UdpRouteFingerprint, EIM_CHANNEL_CAPACITY,
};
use super::fragments::{self, Reassembler};
use super::polling::{PollAction, Polling};
use super::upstream::{self, UpstreamTarget};
use crate::EngineContext;
use arc_swap::ArcSwap;
use proxyfilter_core::{
    is_multicast_or_link_local, AdvancedProtectionConfig, CompiledRuleSnapshot, ConnectionRecord,
    ConnectionState, DnsAndLeakConfig, EngineMode, FlowQuery, MatchOutcome, MemLogCategory,
    MemLogLevel, ProxyProtocol, QuicFallbackPolicy, RuleAction, RuleSource, TransportProtocol,
    UdpPolicy, UpstreamRoute,
};
use smoltcp::iface::{Config as IfaceConfig, Interface, SocketHandle, SocketSet};
use smoltcp::phy::{Device, DeviceCapabilities, Medium, RxToken, TxToken};
use smoltcp::socket::tcp::{
    Socket as SmolTcpSocket, SocketBuffer as SmolTcpBuffer, State as TcpState,
};
use smoltcp::time::{Duration as SmolDuration, Instant as SmolInstant};
use smoltcp::wire::{
    HardwareAddress, IpAddress, IpCidr, IpEndpoint, Ipv4Packet, Ipv6Packet, TcpPacket,
};
use std::collections::{HashMap, VecDeque};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::sync::mpsc;

const RX_SCRATCH_MAX: usize = 65_536;
#[cfg(test)]
const TCP_BUF_SIZE: usize = 65_536;
const MAX_RX_CHUNKS_PER_STEP: usize = 32;
const MAX_INBOUND_PER_STEP: usize = 512;
const QUEUE_PHY_POOL_CAP: usize = 256;
const UDP_REAP_INTERVAL: Duration = Duration::from_millis(250);
const POLICY_REFRESH_INTERVAL: Duration = Duration::from_millis(50);
const TCP_SOCKET_TIMEOUT: SmolDuration = SmolDuration::from_secs(60);
const TCP_KEEP_ALIVE: SmolDuration = SmolDuration::from_secs(30);
const TCP_CLOSE_GRACE: Duration = Duration::from_secs(15);
const TCP_LISTEN_GRACE: Duration = Duration::from_secs(5);

/// Only pure SYN packets with valid L3/L4 checksums may allocate a new smoltcp
/// listener; `SYN|RST`, `SYN|FIN`, or bad-checksum packets would otherwise leave
/// unconsumed wildcard `Listen` sockets that hijack later SYNs to the same target.
pub(super) fn is_valid_tcp_syn(flags: u8, pkt: &[u8]) -> bool {
    if (flags & 0x02) == 0 || (flags & 0x15) != 0 {
        return false;
    }
    let Some(&first) = pkt.first() else {
        return false;
    };
    match first >> 4 {
        4 => {
            let Ok(ip) = Ipv4Packet::new_checked(pkt) else {
                return false;
            };
            if !ip.verify_checksum() {
                return false;
            }
            let Ok(tcp) = TcpPacket::new_checked(ip.payload()) else {
                return false;
            };
            tcp.verify_checksum(&ip.src_addr().into(), &ip.dst_addr().into())
        }
        6 => {
            let Ok(ip) = Ipv6Packet::new_checked(pkt) else {
                return false;
            };
            let Ok(tcp) = TcpPacket::new_checked(ip.payload()) else {
                return false;
            };
            tcp.verify_checksum(&ip.src_addr().into(), &ip.dst_addr().into())
        }
        _ => false,
    }
}

/// Packets kept for one flow while its app is being identified.
pub(super) const PENDING_PACKETS: usize = 32;
/// A refused UDP flow is not decided again (or its app looked up) for this long.
pub(super) const UDP_REFUSED_FOR: Duration = Duration::from_secs(10);

pub(super) type FlowKey = (SocketAddr, SocketAddr);
pub(super) type OwnerAnswer = (
    TransportProtocol,
    FlowKey,
    Option<crate::process::RunningProcessInfo>,
);

fn next_tun_conn_id() -> u64 {
    static NEXT_ID: AtomicU64 = AtomicU64::new(500_000);
    NEXT_ID.fetch_add(1, Ordering::Relaxed)
}

/// Parsed L3/L4 header metadata extracted from a raw IP packet.
#[derive(Debug, Clone)]
pub struct ParsedIpPacket<'a> {
    pub src: SocketAddr,
    pub dst: SocketAddr,
    pub proto: u8, // 6 = TCP, 17 = UDP
    pub tcp_flags: u8,
    pub payload: &'a [u8],
}

/// Maximum number of chained IPv6 extension headers skipped before giving up.
const MAX_IPV6_EXT_HEADERS: usize = 8;

/// Walk up to [`MAX_IPV6_EXT_HEADERS`] standard IPv6 extension headers and
/// return the next-header value plus remaining slice.
///
/// Fragment headers (`44`) are returned verbatim so callers can either detect
/// them (`is_ip_fragment`) or decline to parse them as L4 headers (`parse_ip_packet`).
pub(crate) fn skip_ipv6_ext_headers(
    mut next_header: u8,
    mut payload: &[u8],
) -> Option<(u8, &[u8])> {
    for _ in 0..MAX_IPV6_EXT_HEADERS {
        match next_header {
            // Hop-by-Hop (0), Routing (43), Destination Options (60),
            // Mobility (135), Host Identity (139), Shim6 (140).
            0 | 43 | 60 | 135 | 139 | 140 => {
                if payload.len() < 2 {
                    return None;
                }
                let hdr_len = (usize::from(payload[1]) + 1) * 8;
                if payload.len() < hdr_len {
                    return None;
                }
                next_header = payload[0];
                payload = &payload[hdr_len..];
            }
            // Authentication Header (51): length counted in 4-octet units minus 2.
            51 => {
                if payload.len() < 2 {
                    return None;
                }
                let hdr_len = (usize::from(payload[1]) + 2) * 4;
                if payload.len() < hdr_len {
                    return None;
                }
                next_header = payload[0];
                payload = &payload[hdr_len..];
            }
            // Fragment Header (44): return verbatim for caller inspection.
            44 => return Some((44, payload)),
            _ => return Some((next_header, payload)),
        }
    }
    // Check if the 9th header is already an upper-layer/fragment header vs. too many extensions.
    match next_header {
        0 | 43 | 51 | 60 | 135 | 139 | 140 => None,
        _ => Some((next_header, payload)),
    }
}

/// Parse an IPv4 or IPv6 packet's TCP/UDP header cleanly without panicking on truncated input.
pub fn parse_ip_packet(pkt: &[u8]) -> Option<ParsedIpPacket<'_>> {
    let version = (*pkt.first()?) >> 4;
    match version {
        4 => {
            if pkt.len() < 20 {
                return None;
            }
            let ihl = ((pkt[0] & 0x0F) as usize) * 4;
            let total_len = u16::from_be_bytes([pkt[2], pkt[3]]) as usize;
            if ihl < 20 || total_len < ihl || total_len > pkt.len() {
                return None;
            }
            // Never interpret IPv4 fragments (MF or non-zero offset) as L4 headers.
            let frag = u16::from_be_bytes([pkt[6], pkt[7]]) & 0x3FFF;
            if frag != 0 {
                return None;
            }
            let proto = pkt[9];
            let src_ip = IpAddr::V4(Ipv4Addr::new(pkt[12], pkt[13], pkt[14], pkt[15]));
            let dst_ip = IpAddr::V4(Ipv4Addr::new(pkt[16], pkt[17], pkt[18], pkt[19]));
            parse_l4(src_ip, dst_ip, proto, &pkt[ihl..total_len])
        }
        6 => {
            if pkt.len() < 40 {
                return None;
            }
            let payload_len = u16::from_be_bytes([pkt[4], pkt[5]]) as usize;
            if 40 + payload_len > pkt.len() {
                return None;
            }
            let (proto, l4) = skip_ipv6_ext_headers(pkt[6], &pkt[40..40 + payload_len])?;
            let mut src_bytes = [0u8; 16];
            let mut dst_bytes = [0u8; 16];
            src_bytes.copy_from_slice(&pkt[8..24]);
            dst_bytes.copy_from_slice(&pkt[24..40]);
            parse_l4(
                IpAddr::V6(Ipv6Addr::from(src_bytes)),
                IpAddr::V6(Ipv6Addr::from(dst_bytes)),
                proto,
                l4,
            )
        }
        _ => None,
    }
}

fn parse_l4(src_ip: IpAddr, dst_ip: IpAddr, proto: u8, l4: &[u8]) -> Option<ParsedIpPacket<'_>> {
    match proto {
        6 => {
            if l4.len() < 20 {
                return None;
            }
            let src_port = u16::from_be_bytes([l4[0], l4[1]]);
            let dst_port = u16::from_be_bytes([l4[2], l4[3]]);
            let data_offset = ((l4[12] >> 4) as usize) * 4;
            if data_offset < 20 || data_offset > l4.len() {
                return None;
            }
            Some(ParsedIpPacket {
                src: SocketAddr::new(src_ip, src_port),
                dst: SocketAddr::new(dst_ip, dst_port),
                proto,
                tcp_flags: l4[13],
                payload: &l4[data_offset..],
            })
        }
        17 => {
            if l4.len() < 8 {
                return None;
            }
            let src_port = u16::from_be_bytes([l4[0], l4[1]]);
            let dst_port = u16::from_be_bytes([l4[2], l4[3]]);
            let udp_len = u16::from_be_bytes([l4[4], l4[5]]) as usize;
            if udp_len < 8 || udp_len > l4.len() {
                return None;
            }
            Some(ParsedIpPacket {
                src: SocketAddr::new(src_ip, src_port),
                dst: SocketAddr::new(dst_ip, dst_port),
                proto,
                tcp_flags: 0,
                payload: &l4[8..udp_len],
            })
        }
        _ => None,
    }
}

pub(super) fn internet_checksum(mut sum: u32, data: &[u8]) -> u16 {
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

/// Build a valid checksummed IPv4 or IPv6 UDP datagram to inject back into the TUN device.
pub fn build_udp_packet(src: SocketAddr, dst: SocketAddr, payload: &[u8]) -> Option<Vec<u8>> {
    match (src, dst) {
        (SocketAddr::V4(s), SocketAddr::V4(d)) => {
            let udp_len = 8usize.checked_add(payload.len())?;
            let total_len = 20usize.checked_add(udp_len)?;
            if total_len > u16::MAX as usize {
                return None;
            }
            let mut pkt = vec![0u8; total_len];
            pkt[0] = 0x45; // IPv4, IHL=5
            pkt[2..4].copy_from_slice(&(total_len as u16).to_be_bytes());
            pkt[8] = 64; // TTL
            pkt[9] = 17; // UDP
            pkt[12..16].copy_from_slice(&s.ip().octets());
            pkt[16..20].copy_from_slice(&d.ip().octets());
            let ip_csum = internet_checksum(0, &pkt[..20]);
            pkt[10..12].copy_from_slice(&ip_csum.to_be_bytes());

            pkt[20..22].copy_from_slice(&s.port().to_be_bytes());
            pkt[22..24].copy_from_slice(&d.port().to_be_bytes());
            pkt[24..26].copy_from_slice(&(udp_len as u16).to_be_bytes());
            pkt[28..].copy_from_slice(payload);

            let mut pseudo = 0u32;
            for c in s.ip().octets().as_chunks::<2>().0 {
                pseudo += u32::from(u16::from_be_bytes(*c));
            }
            for c in d.ip().octets().as_chunks::<2>().0 {
                pseudo += u32::from(u16::from_be_bytes(*c));
            }
            pseudo += 17u32 + udp_len as u32;
            let mut udp_csum = internet_checksum(pseudo, &pkt[20..]);
            if udp_csum == 0 {
                udp_csum = 0xFFFF;
            }
            pkt[26..28].copy_from_slice(&udp_csum.to_be_bytes());
            Some(pkt)
        }
        (SocketAddr::V6(s), SocketAddr::V6(d)) => {
            let udp_len = 8usize.checked_add(payload.len())?;
            if udp_len > u16::MAX as usize {
                return None;
            }
            let mut pkt = vec![0u8; 40 + udp_len];
            pkt[0] = 0x60;
            pkt[4..6].copy_from_slice(&(udp_len as u16).to_be_bytes());
            pkt[6] = 17; // Next Header = UDP
            pkt[7] = 64; // Hop Limit
            pkt[8..24].copy_from_slice(&s.ip().octets());
            pkt[24..40].copy_from_slice(&d.ip().octets());

            pkt[40..42].copy_from_slice(&s.port().to_be_bytes());
            pkt[42..44].copy_from_slice(&d.port().to_be_bytes());
            pkt[44..46].copy_from_slice(&(udp_len as u16).to_be_bytes());
            pkt[48..].copy_from_slice(payload);

            let mut pseudo = 0u32;
            for c in s.ip().octets().as_chunks::<2>().0 {
                pseudo += u32::from(u16::from_be_bytes(*c));
            }
            for c in d.ip().octets().as_chunks::<2>().0 {
                pseudo += u32::from(u16::from_be_bytes(*c));
            }
            pseudo += 17u32 + udp_len as u32;
            let mut udp_csum = internet_checksum(pseudo, &pkt[40..]);
            if udp_csum == 0 {
                udp_csum = 0xFFFF;
            }
            pkt[46..48].copy_from_slice(&udp_csum.to_be_bytes());
            Some(pkt)
        }
        _ => None,
    }
}

/// The ICMP "port unreachable" that answers the datagram `payload` sent from
/// `app` to `dst`.
pub(crate) fn build_port_unreachable(
    app: SocketAddr,
    dst: SocketAddr,
    payload: &[u8],
) -> Option<Vec<u8>> {
    let original = build_udp_packet(app, dst, payload)?;
    match (app.ip(), dst.ip()) {
        (IpAddr::V4(app), IpAddr::V4(dst)) => {
            let quoted = &original[..original.len().min(576 - 28)];
            let total = 28 + quoted.len();
            let mut p = vec![0u8; total];
            p[0] = 0x45;
            p[2..4].copy_from_slice(&u16::try_from(total).ok()?.to_be_bytes());
            p[8] = 64;
            p[9] = 1;
            p[12..16].copy_from_slice(&dst.octets());
            p[16..20].copy_from_slice(&app.octets());
            let checksum = internet_checksum(0, &p[..20]);
            p[10..12].copy_from_slice(&checksum.to_be_bytes());
            p[20] = 3;
            p[21] = 3;
            p[28..].copy_from_slice(quoted);
            let checksum = internet_checksum(0, &p[20..]);
            p[22..24].copy_from_slice(&checksum.to_be_bytes());
            Some(p)
        }
        (IpAddr::V6(app), IpAddr::V6(dst)) => {
            let quoted = &original[..original.len().min(1280 - 48)];
            let length = 8 + quoted.len();
            let mut p = vec![0u8; 40 + length];
            p[0] = 0x60;
            p[4..6].copy_from_slice(&u16::try_from(length).ok()?.to_be_bytes());
            p[6] = 58;
            p[7] = 64;
            p[8..24].copy_from_slice(&dst.octets());
            p[24..40].copy_from_slice(&app.octets());
            p[40] = 1;
            p[41] = 4;
            p[48..].copy_from_slice(quoted);
            let pseudo = p[8..40]
                .as_chunks::<2>()
                .0
                .iter()
                .map(|c| u32::from(u16::from_be_bytes(*c)))
                .sum::<u32>()
                + 58
                + length as u32;
            let checksum = internet_checksum(pseudo, &p[40..]);
            p[42..44].copy_from_slice(&checksum.to_be_bytes());
            Some(p)
        }
        _ => None,
    }
}

/// Build an ICMPv4 Type 3 Code 4 (Fragmentation Needed) or ICMPv6 Type 2 Code 0
/// (Packet Too Big) message notifying the local application of `next_hop_mtu`.
pub(crate) fn build_frag_needed(
    app: SocketAddr,
    dst: SocketAddr,
    orig_pkt: &[u8],
    next_hop_mtu: u16,
) -> Option<Vec<u8>> {
    if orig_pkt.is_empty() {
        return None;
    }
    match (app.ip().to_canonical(), dst.ip().to_canonical()) {
        (IpAddr::V4(app_ip), IpAddr::V4(dst_ip)) => {
            let quoted = &orig_pkt[..orig_pkt.len().min(576 - 28)];
            let total = 28 + quoted.len();
            let mut p = vec![0u8; total];
            p[0] = 0x45;
            p[2..4].copy_from_slice(&u16::try_from(total).ok()?.to_be_bytes());
            p[8] = 64;
            p[9] = 1; // ICMPv4
            p[12..16].copy_from_slice(&dst_ip.octets());
            p[16..20].copy_from_slice(&app_ip.octets());
            let ip_csum = internet_checksum(0, &p[..20]);
            p[10..12].copy_from_slice(&ip_csum.to_be_bytes());

            p[20] = 3; // Destination Unreachable
            p[21] = 4; // Fragmentation Needed and DF set
                       // bytes 24..26 unused (0), bytes 26..28 = Next-Hop MTU (RFC 1191)
            p[26..28].copy_from_slice(&next_hop_mtu.to_be_bytes());
            p[28..].copy_from_slice(quoted);
            let icmp_csum = internet_checksum(0, &p[20..]);
            p[22..24].copy_from_slice(&icmp_csum.to_be_bytes());
            Some(p)
        }
        (IpAddr::V6(app_ip), IpAddr::V6(dst_ip)) => {
            let quoted = &orig_pkt[..orig_pkt.len().min(1280 - 48)];
            let length = 8 + quoted.len();
            let mut p = vec![0u8; 40 + length];
            p[0] = 0x60;
            p[4..6].copy_from_slice(&u16::try_from(length).ok()?.to_be_bytes());
            p[6] = 58; // ICMPv6
            p[7] = 64;
            p[8..24].copy_from_slice(&dst_ip.octets());
            p[24..40].copy_from_slice(&app_ip.octets());

            p[40] = 2; // Packet Too Big
            p[41] = 0; // Code 0
            p[44..48].copy_from_slice(&u32::from(next_hop_mtu).to_be_bytes());
            p[48..].copy_from_slice(quoted);
            let pseudo = p[8..40]
                .as_chunks::<2>()
                .0
                .iter()
                .map(|c| u32::from(u16::from_be_bytes(*c)))
                .sum::<u32>()
                + 58
                + length as u32;
            let icmp_csum = internet_checksum(pseudo, &p[40..]);
            p[42..44].copy_from_slice(&icmp_csum.to_be_bytes());
            Some(p)
        }
        _ => None,
    }
}

/// Effective inner IP MTU for outbound UDP datagrams after accounting for
/// upstream proxy encapsulation (SOCKS5 UDP header or Shadowsocks AEAD salt/tag)
/// so outer frames stay below common WAN / PPPoE MTUs without IP fragmentation.
#[cfg_attr(not(any(windows, test)), allow(dead_code))]
pub(crate) fn effective_udp_mtu(
    action: &RuleAction,
    node: Option<&UpstreamRoute>,
    is_ipv6: bool,
) -> u16 {
    effective_udp_mtu_with_physical(action, node, is_ipv6, None)
}

/// Effective inner IP MTU for outbound UDP datagrams accounting for both the
/// active physical egress interface MTU (`min(1500, physical_mtu)`, e.g. PPPoE
/// 1492 or VPN 1400–1420) and upstream proxy encapsulation overhead.
pub(crate) fn effective_udp_mtu_with_physical(
    action: &RuleAction,
    node: Option<&UpstreamRoute>,
    is_ipv6: bool,
    physical_mtu: Option<u16>,
) -> u16 {
    let base = physical_mtu
        .filter(|&m| m >= 576)
        .map_or(1500, |m| m.min(1500));
    let overhead: u16 = match action {
        RuleAction::Direct | RuleAction::DirectNic(_) => 0,
        RuleAction::Proxy(_) => match node.map(|route| route.exit.protocol) {
            Some(ProxyProtocol::Shadowsocks) => {
                if is_ipv6 {
                    100
                } else {
                    80
                }
            }
            _ => {
                if is_ipv6 {
                    60
                } else {
                    48
                }
            }
        },
        _ => 0,
    };
    let min_mtu = if is_ipv6 { 1280 } else { 576 };
    base.saturating_sub(overhead).max(min_mtu)
}

///Return `true` when the first UDP:443 datagram starts with an IETF QUIC
/// Long Header (Form bit = 1, Fixed bit = 1 per RFC 9000 §17.2) carrying a
/// 4-byte version field. Non-QUIC protocols sharing UDP:443 (STUN/TURN, DTLS,
/// SRTP, QQ, RakNet/NetherNet) leave `(first & 0xC0) != 0xC0` and are not
/// blocked by QUIC fallback/block policies.
pub(crate) fn looks_like_quic_packet(payload: &[u8]) -> bool {
    payload.len() >= 5 && (payload[0] & 0xC0) == 0xC0
}

/// Captured inbound UDP datagram along with DF flag and minimal IP prefix for
/// zero-RTT PMTUD ICMP Frag Needed / Packet Too Big feedback.
pub(super) struct InboundUdpDatagram {
    pub(super) payload: Vec<u8>,
    pub(super) df_set: bool,
    pub(super) orig_len: usize,
    pub(super) orig_prefix: Vec<u8>,
}

impl InboundUdpDatagram {
    pub(super) fn from_packet(pkt: &[u8], payload: &[u8]) -> Self {
        let is_v6 = pkt.first().is_some_and(|b| b >> 4 == 6);
        let df_set = if is_v6 {
            true
        } else {
            pkt.len() >= 20 && (pkt[6] & 0x40) != 0
        };
        let orig_len = pkt.len();
        // Avoid copying IP headers for normal packets smaller than the lowest
        // effective proxy MTU (1400 bytes for Shadowsocks IPv6).
        let orig_prefix = if df_set && orig_len > 1399 {
            let cap = if is_v6 { 1280 - 48 } else { 576 - 28 };
            pkt[..pkt.len().min(cap)].to_vec()
        } else {
            Vec::new()
        };
        Self {
            payload: payload.to_vec(),
            df_set,
            orig_len,
            orig_prefix,
        }
    }

    pub(super) fn quote_for_icmp(&self, src: SocketAddr, dst: SocketAddr) -> Option<Vec<u8>> {
        if !self.orig_prefix.is_empty() {
            Some(self.orig_prefix.clone())
        } else {
            build_udp_packet(src, dst, &self.payload)
        }
    }
}

/// Virtual `smoltcp::phy::Device` buffering packets between `TunDevice` and `smoltcp::iface::Interface`.
struct QueuePhy {
    mtu: usize,
    rx_queue: VecDeque<Vec<u8>>,
    tx_queue: VecDeque<Vec<u8>>,
    rx_current: Vec<u8>,
    pool: Vec<Vec<u8>>,
}

impl QueuePhy {
    fn new(mtu: usize) -> Self {
        Self {
            mtu,
            rx_queue: VecDeque::with_capacity(64),
            tx_queue: VecDeque::with_capacity(64),
            rx_current: Vec::new(),
            pool: Vec::new(),
        }
    }

    fn copy_from_slice(&mut self, data: &[u8]) -> Vec<u8> {
        let mut buf = self
            .pool
            .pop()
            .unwrap_or_else(|| Vec::with_capacity(self.mtu.max(data.len())));
        buf.clear();
        buf.extend_from_slice(data);
        buf
    }

    fn recycle(&mut self, mut buf: Vec<u8>) {
        if self.pool.len() < QUEUE_PHY_POOL_CAP
            && buf.capacity() > 0
            && buf.capacity() <= self.mtu.saturating_add(128)
        {
            buf.clear();
            self.pool.push(buf);
        }
    }

    fn clear_idle_pool(&mut self) {
        self.pool.clear();
        self.rx_current = Vec::new();
    }
}

struct QueueRxToken<'a>(&'a [u8]);
impl RxToken for QueueRxToken<'_> {
    fn consume<R, F>(self, f: F) -> R
    where
        F: FnOnce(&[u8]) -> R,
    {
        f(self.0)
    }
}

struct QueueTxToken<'a> {
    tx_queue: &'a mut VecDeque<Vec<u8>>,
    pool: &'a mut Vec<Vec<u8>>,
    mtu: usize,
}
impl TxToken for QueueTxToken<'_> {
    fn consume<R, F>(self, len: usize, f: F) -> R
    where
        F: FnOnce(&mut [u8]) -> R,
    {
        let mut buf = self
            .pool
            .pop()
            .unwrap_or_else(|| Vec::with_capacity(self.mtu.max(len)));
        buf.clear();
        buf.resize(len, 0);
        let res = f(&mut buf);
        self.tx_queue.push_back(buf);
        res
    }
}

impl Device for QueuePhy {
    type RxToken<'a>
        = QueueRxToken<'a>
    where
        Self: 'a;
    type TxToken<'a>
        = QueueTxToken<'a>
    where
        Self: 'a;

    fn receive(
        &mut self,
        _timestamp: SmolInstant,
    ) -> Option<(Self::RxToken<'_>, Self::TxToken<'_>)> {
        let pkt = self.rx_queue.pop_front()?;
        let prev = std::mem::replace(&mut self.rx_current, pkt);
        if prev.capacity() > 0 {
            self.recycle(prev);
        }
        Some((
            QueueRxToken(&self.rx_current),
            QueueTxToken {
                tx_queue: &mut self.tx_queue,
                pool: &mut self.pool,
                mtu: self.mtu,
            },
        ))
    }

    fn transmit(&mut self, _timestamp: SmolInstant) -> Option<Self::TxToken<'_>> {
        Some(QueueTxToken {
            tx_queue: &mut self.tx_queue,
            pool: &mut self.pool,
            mtu: self.mtu,
        })
    }

    fn capabilities(&self) -> DeviceCapabilities {
        let mut caps = DeviceCapabilities::default();
        caps.medium = Medium::Ip;
        caps.max_transmission_unit = self.mtu;
        caps.checksum.tcp = smoltcp::phy::Checksum::Tx;
        caps
    }
}

struct TcpBridge {
    handle: SocketHandle,
    to_upstream: Option<mpsc::Sender<Vec<u8>>>,
    pending_rx: Option<Vec<u8>>,
    from_upstream: mpsc::Receiver<Vec<u8>>,
    pending_tx: AdaptiveStagingBuffer,
    upstream_closed: bool,
    /// Set while the upload channel is full so the relay wakes us only when unstalled.
    rx_stalled: Arc<AtomicBool>,
    /// Set by the relay when the app should see a reset, not a close.
    reset: Arc<AtomicBool>,
    /// The reset was handed to smoltcp; the socket goes away once it is sent.
    aborted: bool,
    created_at: Instant,
    closed_at: Option<Instant>,
}

pub(super) enum UdpSessionChannel {
    /// Shared Full-Cone EIM+EIF transport keyed by `(app_src, UdpOutboundKey)`.
    Eim {
        transport_key: EimTransportKey,
        tx: mpsc::Sender<EimCommand>,
        alive: eim::SubflowAlive,
    },
    /// Dedicated worker channel (built-in DNS hijack or DNS-over-TCP fallback).
    Dedicated(mpsc::Sender<Vec<u8>>),
}

pub(super) struct UdpSessionEntry {
    pub(super) channel: UdpSessionChannel,
    pub(super) owner: (u32, String, String),
    pub(super) domain: Option<String>,
    pub(super) announced: Option<String>,
    pub(super) fingerprint: UdpRouteFingerprint,
    pub(super) effective_mtu: u16,
    pub(super) is_dns_hijack: bool,
    pub(super) is_quic: bool,
    pub(super) last_active: Instant,
    pub(super) idle_timeout: Duration,
}

impl UdpSessionEntry {
    pub(super) fn is_closed(&self) -> bool {
        match &self.channel {
            UdpSessionChannel::Eim { tx, alive, .. } => tx.is_closed() || !alive.is_alive(),
            UdpSessionChannel::Dedicated(tx) => tx.is_closed(),
        }
    }

    pub(super) fn owner_tuple(&self) -> (u32, &str, &str) {
        (self.owner.0, &self.owner.1, &self.owner.2)
    }

    /// Forward `payload` to the active transport/worker. Returns `Err(payload)`
    /// only when the backing channel or subflow has already closed so the caller can re-open.
    pub(super) fn try_send(
        &mut self,
        orig_dst: SocketAddr,
        payload: Vec<u8>,
    ) -> Result<(), Vec<u8>> {
        self.last_active = Instant::now();
        match &self.channel {
            UdpSessionChannel::Eim { tx, alive, .. } => {
                if !alive.is_alive() {
                    return Err(payload);
                }
                let pkt = EimOutboundPacket {
                    orig_dst,
                    target_domain: self.domain.clone().or_else(|| self.announced.clone()),
                    named: self.domain.is_none() && self.announced.is_some(),
                    is_fake_ip: self.domain.is_some(),
                    payload,
                    flow: None,
                    alive: None,
                    effective_mtu: self.effective_mtu,
                };
                match tx.try_send(EimCommand::Send(pkt)) {
                    Ok(()) | Err(mpsc::error::TrySendError::Full(_)) => Ok(()),
                    Err(mpsc::error::TrySendError::Closed(EimCommand::Send(pkt))) => {
                        Err(pkt.payload)
                    }
                    Err(mpsc::error::TrySendError::Closed(EimCommand::DropFlow(_))) => {
                        unreachable!()
                    }
                }
            }
            UdpSessionChannel::Dedicated(tx) => match tx.try_send(payload) {
                Ok(()) | Err(mpsc::error::TrySendError::Full(_)) => Ok(()),
                Err(mpsc::error::TrySendError::Closed(pkt)) => Err(pkt),
            },
        }
    }
}

/// Result of admitting and starting a UDP flow, shared by `smoltcp` and the
/// Windows System Stack loop.
pub(super) enum UdpOutcome {
    Refused {
        send_unreachable: bool,
    },
    /// Every initial datagram exceeded `effective_mtu` with DF set; reply with
    /// ICMP Frag Needed / PTB without refusing or opening an empty flow.
    PmtudOnly {
        icmp_packets: Vec<Vec<u8>>,
    },
    Started {
        entry: Box<UdpSessionEntry>,
        icmp_packets: Vec<Vec<u8>>,
    },
}

/// Revalidate existing UDP sessions per-flow when policy snapshots change,
/// keeping unaffected sessions (and their shared EIM `UDP ASSOCIATE`) alive
/// while immediately evicting sessions whose route or policy changed.
pub(super) fn refresh_udp_policy(
    ctx: &EngineContext,
    policy: &mut Option<(
        Arc<CompiledRuleSnapshot>,
        Arc<AdvancedProtectionConfig>,
        Arc<DnsAndLeakConfig>,
    )>,
    sessions: &mut HashMap<FlowKey, UdpSessionEntry>,
    transports: &mut HashMap<EimTransportKey, EimTransportHandle>,
    refused: &mut HashMap<FlowKey, (Instant, bool)>,
) -> Arc<DnsAndLeakConfig> {
    let rules = ctx.rules.snapshot();
    let protection = ctx.protection.load_full();
    let dns_cfg = ctx.dns_cfg.load_full();
    let current = policy.as_ref().is_some_and(|(r, p, d)| {
        Arc::ptr_eq(r, &rules) && Arc::ptr_eq(p, &protection) && Arc::ptr_eq(d, &dns_cfg)
    });
    if !current {
        refused.clear();
        let new_idle = Duration::from_secs(dns_cfg.udp_session_timeout_secs.clamp(1, 86_400));
        let mut evicted = Vec::new();
        for (&key, entry) in sessions.iter_mut() {
            let new_fp = eim::compute_udp_fingerprint(
                ctx,
                &rules,
                &protection,
                &dns_cfg,
                entry.owner_tuple(),
                entry.domain.as_deref(),
                entry.announced.as_deref(),
                key.1,
                Some(entry.is_quic),
            );
            if eim::fingerprint_still_valid(
                &entry.fingerprint,
                &new_fp,
                &rules,
                TransportProtocol::Udp,
            ) {
                entry.idle_timeout = new_idle;
            } else {
                evicted.push(key);
            }
        }
        for key in evicted {
            if let Some(entry) = sessions.remove(&key) {
                if let UdpSessionChannel::Eim { transport_key, .. } = entry.channel {
                    if let Some(handle) = transports.get(&transport_key) {
                        handle.drop_flow(key.1);
                    }
                }
            }
        }
        transports.retain(|_, h| !h.is_closed());
        *policy = Some((rules, protection, Arc::clone(&dns_cfg)));
    }
    dns_cfg
}

/// Reap expired or closed UDP sessions and notify shared EIM transports of
/// expired subflows.
pub(super) fn reap_udp_sessions(
    sessions: &mut HashMap<FlowKey, UdpSessionEntry>,
    transports: &mut HashMap<EimTransportKey, EimTransportHandle>,
    refused: &mut HashMap<FlowKey, (Instant, bool)>,
) {
    let mut expired = Vec::new();
    for (&key, s) in sessions.iter() {
        if s.is_closed() || s.last_active.elapsed() >= s.idle_timeout {
            expired.push((key, s.last_active.elapsed() >= s.idle_timeout));
        }
    }
    for (key, timed_out) in expired {
        if let Some(entry) = sessions.remove(&key) {
            if timed_out {
                if let UdpSessionChannel::Eim { transport_key, .. } = entry.channel {
                    if let Some(handle) = transports.get(&transport_key) {
                        handle.drop_flow(key.1);
                    }
                }
            }
        }
    }
    transports.retain(|_, h| !h.is_closed());
    refused.retain(|_, (at, _)| at.elapsed() < UDP_REFUSED_FOR);
}

/// Complete user-space TCP/UDP TUN packet processor backed by `smoltcp 0.14`.
pub struct TunStack {
    started: Instant,
    ipv4_addr: Ipv4Addr,
    ipv4_prefix: u8,
    /// Explicit opt-in: without it the stack must ignore IPv6 packets even
    /// though smoltcp is technically dual-stack, so an old configuration
    /// never silently expands its interception scope.
    ipv6_enabled: bool,
    phy: QueuePhy,
    iface: Interface,
    sockets: SocketSet<'static>,
    tcp_sessions: HashMap<(SocketAddr, SocketAddr), TcpBridge>,
    udp_sessions: HashMap<(SocketAddr, SocketAddr), UdpSessionEntry>,
    eim_transports: HashMap<EimTransportKey, EimTransportHandle>,
    udp_policy: Option<(
        Arc<CompiledRuleSnapshot>,
        Arc<AdvancedProtectionConfig>,
        Arc<DnsAndLeakConfig>,
    )>,
    /// Tells the packet thread that another thread has work for it.
    wake: Waker,
    udp_reply_tx: mpsc::Sender<Vec<u8>>,
    udp_reply_rx: mpsc::Receiver<Vec<u8>>,
    /// Echo replies come back through `udp_reply_tx`, whole IP packets too.
    pinger: super::icmp::Pinger,
    guard: OutboundGuard,
    buffer_cfg: ResolvedTunBuffer,
    rx_scratch: Vec<u8>,
    closed_grow_events: u64,
    closed_shrink_events: u64,
    /// New flows waiting for the lookup thread to name their app. The stack
    /// keeps moving every other flow meanwhile.
    pending_tcp: HashMap<FlowKey, Vec<Vec<u8>>>,
    pending_udp: HashMap<FlowKey, Vec<InboundUdpDatagram>>,
    /// UDP flows whose app is known but whose QUIC hello is only half here,
    /// with the time they are decided anyway. Their datagrams stay in
    /// `pending_udp`.
    half_hello: HashMap<FlowKey, (Option<crate::process::RunningProcessInfo>, Instant)>,
    udp_refused: HashMap<FlowKey, (Instant, bool)>,
    fragments: Reassembler,
    next_fragment_id: u32,
    owners_tx: std::sync::mpsc::Sender<OwnerAnswer>,
    owners_rx: std::sync::mpsc::Receiver<OwnerAnswer>,
    /// Unit tests drive single steps with synthetic addresses; they look up
    /// in place so one step still opens a flow.
    inline_owner_lookup: bool,
}

impl TunStack {
    pub fn new(cfg: &TunConfig) -> Self {
        let started = Instant::now();
        let mut phy = QueuePhy::new(usize::from(cfg.mtu));
        let mut iface_cfg = IfaceConfig::new(HardwareAddress::Ip);
        iface_cfg.random_seed = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0x5a5a_1981_8001);
        let now = SmolInstant::from_millis(0);
        let mut iface = Interface::new(iface_cfg, &mut phy, now);
        iface.set_any_ip(true);
        iface.update_ip_addrs(|addrs| {
            let _ = addrs.push(IpCidr::new(IpAddress::Ipv4(cfg.ipv4_addr), cfg.ipv4_prefix));
            // An old (v4-only) config must not silently gain IPv6 interception
            // just because the stack is technically dual-stack.
            if cfg.ipv6_enabled {
                let _ = addrs.push(IpCidr::new(IpAddress::Ipv6(cfg.ipv6_addr), cfg.ipv6_prefix));
            }
        });
        let _ = iface.routes_mut().add_default_ipv4_route(cfg.ipv4_addr);
        if cfg.ipv6_enabled {
            let _ = iface.routes_mut().add_default_ipv6_route(cfg.ipv6_addr);
        }

        let (udp_reply_tx, udp_reply_rx) = mpsc::channel(1024);
        let (owners_tx, owners_rx) = std::sync::mpsc::channel();
        Self {
            started,
            ipv4_addr: cfg.ipv4_addr,
            ipv4_prefix: cfg.ipv4_prefix,
            ipv6_enabled: cfg.ipv6_enabled,
            phy,
            iface,
            sockets: SocketSet::new(vec![]),
            tcp_sessions: HashMap::new(),
            udp_sessions: HashMap::new(),
            eim_transports: HashMap::new(),
            udp_policy: None,
            wake: Arc::new(|| {}),
            udp_reply_tx,
            udp_reply_rx,
            pinger: super::icmp::Pinger::new(cfg),
            guard: cfg.outbound_guard,
            buffer_cfg: ResolvedTunBuffer::from(&cfg.buffer),
            rx_scratch: vec![0u8; RX_SCRATCH_MAX],
            closed_grow_events: 0,
            closed_shrink_events: 0,
            pending_tcp: HashMap::new(),
            pending_udp: HashMap::new(),
            half_hello: HashMap::new(),
            udp_refused: HashMap::new(),
            fragments: Reassembler::default(),
            next_fragment_id: 0,
            owners_tx,
            owners_rx,
            inline_owner_lookup: cfg!(test),
        }
    }

    /// Whether flows are waiting for their app to be identified.
    pub fn has_pending(&self) -> bool {
        !self.pending_tcp.is_empty() || !self.pending_udp.is_empty()
    }

    /// Whether any TCP bridge is currently open (enables 1 ms wake polling).
    pub fn has_active_tcp(&self) -> bool {
        !self.tcp_sessions.is_empty()
    }

    /// Live snapshot of Tier-1 ring and Tier-2 adaptive staging memory usage.
    pub fn buffer_stats(&self) -> TunBufferStats {
        let mut staging_bytes_allocated = 0usize;
        let mut staging_bytes_buffered = 0usize;
        let mut grow_events = self.closed_grow_events;
        let mut shrink_events = self.closed_shrink_events;
        for bridge in self.tcp_sessions.values() {
            staging_bytes_allocated =
                staging_bytes_allocated.saturating_add(bridge.pending_tx.capacity());
            staging_bytes_buffered = staging_bytes_buffered.saturating_add(bridge.pending_tx.len());
            grow_events = grow_events.saturating_add(bridge.pending_tx.grow_events);
            shrink_events = shrink_events.saturating_add(bridge.pending_tx.shrink_events);
        }
        TunBufferStats {
            active_tcp_flows: self.tcp_sessions.len(),
            ring_bytes_total: self
                .tcp_sessions
                .len()
                .saturating_mul(self.buffer_cfg.ring_bytes.saturating_mul(2)),
            staging_bytes_allocated,
            staging_bytes_buffered,
            grow_events,
            shrink_events,
        }
    }

    #[cfg(test)]
    pub(crate) fn set_inline_owner_lookup(&mut self, inline: bool) {
        self.inline_owner_lookup = inline;
    }

    /// Open the flows whose owner lookups have finished.
    fn take_owner_answers(
        &mut self,
        ctx: &Arc<EngineContext>,
        rt: &tokio::runtime::Handle,
    ) -> usize {
        let mut done = 0;
        while let Ok((proto, key, owner)) = self.owners_rx.try_recv() {
            done += 1;
            if proto == TransportProtocol::Udp {
                if let Some(datagrams) = self.pending_udp.remove(&key) {
                    if hello_cut_short(ctx, key.1, owner.as_ref(), &datagrams) {
                        self.pending_udp.insert(key, datagrams);
                        self.half_hello
                            .insert(key, (owner, Instant::now() + crate::sniff::QUIC_WAIT));
                    } else {
                        self.open_udp(key, owner, datagrams, ctx, rt);
                    }
                }
            } else if let Some(packets) = self.pending_tcp.remove(&key) {
                if self.open_tcp(key, owner, ctx, rt) {
                    self.phy.rx_queue.extend(packets);
                } else if let Some(syn) = packets.first() {
                    self.refuse(syn);
                }
            }
        }
        done
    }

    /// Decide the UDP flows whose QUIC hello is complete now, or never came.
    fn take_hellos(&mut self, ctx: &Arc<EngineContext>, rt: &tokio::runtime::Handle) {
        let now = Instant::now();
        let ready: Vec<FlowKey> = self
            .half_hello
            .iter()
            .filter(|(key, (_, until))| {
                now >= *until
                    || self.pending_udp.get(*key).is_none_or(|dgrams| {
                        let payloads: Vec<Vec<u8>> =
                            dgrams.iter().map(|d| d.payload.clone()).collect();
                        crate::sniff::quic_host(&payloads) != crate::sniff::Found::More
                    })
            })
            .map(|(key, _)| *key)
            .collect();
        for key in ready {
            let owner = self.half_hello.remove(&key).and_then(|(owner, _)| owner);
            if let Some(datagrams) = self.pending_udp.remove(&key) {
                self.open_udp(key, owner, datagrams, ctx, rt);
            }
        }
    }

    fn queue_owner_lookup(&self, proto: TransportProtocol, key: FlowKey) {
        let tx = self.owners_tx.clone();
        let wake = Arc::clone(&self.wake);
        crate::process::resolver::resolve_with((proto, key.0, key.1), move |owner| {
            let _ = tx.send((proto, key, owner));
            wake();
        });
    }

    fn smol_now(&self) -> SmolInstant {
        SmolInstant::from_millis(self.started.elapsed().as_millis().min(i64::MAX as u128) as i64)
    }

    /// Process one batch of inbound packets from `device`, drive `smoltcp`, pump TCP/UDP bridges,
    /// and flush outbound packets back to `device`.
    pub fn step(
        &mut self,
        device: &dyn TunDevice,
        ctx: &Arc<EngineContext>,
        rt: &tokio::runtime::Handle,
    ) -> usize {
        self.step_inner(device, ctx, rt, true, true)
    }

    fn step_inner(
        &mut self,
        device: &dyn TunDevice,
        ctx: &Arc<EngineContext>,
        rt: &tokio::runtime::Handle,
        refresh_policy: bool,
        reap_udp: bool,
    ) -> usize {
        if refresh_policy {
            self.buffer_cfg = ResolvedTunBuffer::from(&ctx.protection.load().tun_buffer);
            refresh_udp_policy(
                ctx,
                &mut self.udp_policy,
                &mut self.udp_sessions,
                &mut self.eim_transports,
                &mut self.udp_refused,
            );
        }
        let mut processed = self.take_owner_answers(ctx, rt);
        // 1. Pull up to MAX_INBOUND_PER_STEP packets via borrowed slices so steady-state
        //    RX avoids per-packet heap allocation.
        for _ in 0..MAX_INBOUND_PER_STEP {
            let mut got = false;
            let _ = device.try_recv_with(&mut |raw| {
                got = true;
                self.handle_inbound_slice(raw, ctx, rt);
            });
            if got {
                processed += 1;
            } else {
                break;
            }
        }

        if !self.half_hello.is_empty() {
            self.take_hellos(ctx, rt);
        }

        // 2. Drain ingress first, then pump TCP bridges to free receive buffers
        //    before polling egress so updated windows and staged TX leave immediately.
        if processed > 0 || !self.tcp_sessions.is_empty() || !self.phy.rx_queue.is_empty() {
            let now = self.smol_now();
            self.iface.poll_maintenance(now);
            while !matches!(
                self.iface
                    .poll_ingress_single(now, &mut self.phy, &mut self.sockets),
                smoltcp::iface::PollIngressSingleResult::None
            ) {}
            for _ in 0..3 {
                let moved = self.pump_tcp_bridges();
                if moved {
                    processed += 1;
                }
                let now = self.smol_now();
                while self
                    .iface
                    .poll_egress(now, &mut self.phy, &mut self.sockets)
                    != smoltcp::iface::PollResult::None
                {}
                if !moved {
                    break;
                }
            }
        }

        // 5. Flush smoltcp TX packets + UDP reply packets back into the TUN device.
        while let Some(pkt) = self.phy.tx_queue.pop_front() {
            let _ = device.send(&pkt);
            self.phy.recycle(pkt);
        }
        while let Ok(pkt) = self.udp_reply_rx.try_recv() {
            if let Some(reply) = parse_ip_packet(&pkt) {
                if let Some(session) = self.udp_sessions.get_mut(&(reply.dst, reply.src)) {
                    session.last_active = Instant::now();
                }
            }
            self.next_fragment_id = self.next_fragment_id.wrapping_add(1);
            for part in fragments::split(pkt, self.phy.mtu, self.next_fragment_id) {
                let _ = device.send(&part);
            }
            processed += 1;
        }

        // 6. Reap closed or idle UDP sessions and shrink idle buffer pools periodically.
        if reap_udp {
            reap_udp_sessions(
                &mut self.udp_sessions,
                &mut self.eim_transports,
                &mut self.udp_refused,
            );
            if self.tcp_sessions.is_empty()
                && self.phy.rx_queue.is_empty()
                && self.phy.tx_queue.is_empty()
            {
                self.phy.clear_idle_pool();
            }
        }

        processed
    }

    fn handle_inbound_slice(
        &mut self,
        raw: &[u8],
        ctx: &Arc<EngineContext>,
        rt: &tokio::runtime::Handle,
    ) {
        if fragments::is_fragment(raw) {
            let Some(whole) = self.fragments.accept(raw.to_vec()) else {
                return;
            };
            self.handle_whole_packet(&whole, ctx, rt);
            return;
        }
        self.handle_whole_packet(raw, ctx, rt);
    }

    fn handle_whole_packet(
        &mut self,
        pkt: &[u8],
        ctx: &Arc<EngineContext>,
        rt: &tokio::runtime::Handle,
    ) {
        if self
            .pinger
            .take(pkt, ctx, rt, &self.udp_reply_tx, &self.wake)
        {
            return;
        }
        let Some(parsed) = parse_ip_packet(pkt) else {
            return;
        };
        let dst_ip = parsed.dst.ip().to_canonical();
        // A v4-only configuration must never silently gain v6 interception.
        // Drop native v6 packets before they reach smoltcp regardless of its
        // `any_ip` setting or accidental host v6 traffic on the adapter.
        if dst_ip.is_ipv6() && !self.ipv6_enabled {
            return;
        }
        // Never intercept multicast/broadcast/unspecified noise or the
        // tunnel subnet's own directed broadcast address.
        if dst_ip.is_multicast()
            || dst_ip.is_unspecified()
            || super::broadcast::is_tun_broadcast(dst_ip, self.ipv4_addr, self.ipv4_prefix)
        {
            return;
        }
        match parsed.proto {
            6 => self.handle_tcp_packet(parsed.src, parsed.dst, parsed.tcp_flags, pkt, ctx, rt),
            17 => {
                let dgram = InboundUdpDatagram::from_packet(pkt, parsed.payload);
                self.handle_udp_packet(parsed.src, parsed.dst, dgram, ctx, rt);
            }
            _ => {}
        }
    }

    fn handle_tcp_packet(
        &mut self,
        src: SocketAddr,
        dst: SocketAddr,
        flags: u8,
        pkt: &[u8],
        ctx: &Arc<EngineContext>,
        rt: &tokio::runtime::Handle,
    ) {
        let key = (src, dst);
        let is_syn = is_valid_tcp_syn(flags, pkt);
        if let Some(waiting) = self.pending_tcp.get_mut(&key) {
            if waiting.len() < PENDING_PACKETS {
                waiting.push(pkt.to_vec());
            }
            return;
        }
        if is_syn && !self.tcp_sessions.contains_key(&key) {
            let dns = ctx.dns_cfg.load_full();
            if dns.bypass_lan_multicast
                && (is_multicast_or_link_local(dst.ip())
                    || super::broadcast::is_local_broadcast(dst.ip()))
            {
                return;
            }
            let limit = crate::limits::tun_tcp_limit(ctx);
            if self.tcp_sessions.len() + self.pending_tcp.len() >= limit {
                crate::limits::note_limit_reached(ctx, "TUN", limit);
                return;
            }
            if !self.inline_owner_lookup {
                self.pending_tcp.insert(key, vec![pkt.to_vec()]);
                self.queue_owner_lookup(TransportProtocol::Tcp, key);
                return;
            }
            let owner = crate::process::lookup_tcp_owner(src, dst);
            if !self.open_tcp(key, owner, ctx, rt) {
                self.refuse(pkt);
                return;
            }
        }

        if self.tcp_sessions.contains_key(&key) {
            let pooled = self.phy.copy_from_slice(pkt);
            self.phy.rx_queue.push_back(pooled);
        }
    }

    /// Decide a new TCP flow once its app is known and open its smoltcp
    /// socket. `false` means it was refused and recorded.
    ///
    /// When a rule may hinge on the host name, the connection is accepted
    /// first and decided from what the app sends.
    fn open_tcp(
        &mut self,
        key: FlowKey,
        owner: Option<crate::process::RunningProcessInfo>,
        ctx: &Arc<EngineContext>,
        rt: &tokio::runtime::Handle,
    ) -> bool {
        let dst = key.1;
        let guard = self.guard;
        let later = known_only_by_address(dst)
            && crate::sniff::wants_host(
                ctx,
                &ctx.rules.snapshot(),
                crate::sniff::app_of(owner.as_ref()),
                dst,
                TransportProtocol::Tcp,
            );
        let route = if later {
            None
        } else {
            match decide_tcp(ctx, key, owner.clone(), None, guard) {
                Some(route) => Some(route),
                None => return false,
            }
        };

        // Open a dedicated smoltcp TCP listener using the active profile's ring size.
        let ring_bytes = self.buffer_cfg.ring_bytes;
        let mut sock = SmolTcpSocket::new(
            SmolTcpBuffer::new(vec![0u8; ring_bytes]),
            SmolTcpBuffer::new(vec![0u8; ring_bytes]),
        );
        sock.set_nagle_enabled(!self.buffer_cfg.tcp_nodelay);
        sock.set_timeout(Some(TCP_SOCKET_TIMEOUT));
        sock.set_keep_alive(Some(TCP_KEEP_ALIVE));
        let endpoint = IpEndpoint::new(dst.ip().into(), dst.port());
        if sock.listen(endpoint).is_err() {
            // Dropping `route` records the flow as failed.
            return false;
        }
        let handle = self.sockets.add(sock);
        let (to_up_tx, mut to_up_rx) = mpsc::channel::<Vec<u8>>(64);
        let (from_up_tx, from_up_rx) = mpsc::channel::<Vec<u8>>(64);
        let now = Instant::now();
        let reset = Arc::new(AtomicBool::new(false));
        let rx_stalled = Arc::new(AtomicBool::new(false));

        self.tcp_sessions.insert(
            key,
            TcpBridge {
                handle,
                to_upstream: Some(to_up_tx),
                pending_rx: None,
                from_upstream: from_up_rx,
                pending_tx: AdaptiveStagingBuffer::new(now),
                upstream_closed: false,
                rx_stalled: Arc::clone(&rx_stalled),
                reset: Arc::clone(&reset),
                aborted: false,
                created_at: now,
                closed_at: None,
            },
        );

        let ctx = Arc::clone(ctx);
        let wake = Arc::clone(&self.wake);
        rt.spawn(async move {
            let (route, head) = match route {
                Some(route) => (Some(route), Vec::new()),
                None => {
                    let (host, head) = crate::sniff::read_host(&mut to_up_rx, dst.port()).await;
                    (decide_tcp(&ctx, key, owner, host.as_deref(), guard), head)
                }
            };
            match route {
                // DNS sent into the tunnel is answered here, never forwarded.
                Some(TcpRoute::Dns(service, flow)) => {
                    crate::dns::serve_bridge(service, to_up_rx, from_up_tx).await;
                    flow.close();
                }
                Some(TcpRoute::Relay(req)) => {
                    upstream::run_tcp(*req, head, to_up_rx, from_up_tx, &reset, &wake, &rx_stalled)
                        .await;
                }
                None => reset.store(true, Ordering::Release),
            }
            wake();
        });
        true
    }

    /// Answer a refused SYN with a reset, so the app fails at once instead of
    /// resending into silence until its connect timeout.
    fn refuse(&mut self, syn: &[u8]) {
        if let Some(reply) = build_tcp_reset(syn) {
            self.phy.tx_queue.push_back(reply);
        }
    }

    fn pump_tcp_bridges(&mut self) -> bool {
        let mut dead = Vec::new();
        let mut moved = false;
        let now = Instant::now();
        let buf_cfg = self.buffer_cfg;
        for (&key, bridge) in &mut self.tcp_sessions {
            let sock = self.sockets.get_mut::<SmolTcpSocket>(bridge.handle);
            if bridge.aborted {
                // The poll since the abort has sent the reset.
                dead.push(key);
                continue;
            }
            if !sock.may_send() && !matches!(sock.state(), TcpState::Listen | TcpState::SynReceived)
            {
                bridge.from_upstream.close();
            }
            if sock.state() == TcpState::Closed && !bridge.upstream_closed {
                // The guest aborted (RST or retransmission timeout) before we closed locally;
                // release buffered channels immediately so upstream relays do not orphan.
                bridge.pending_rx = None;
                bridge.to_upstream = None;
                bridge.from_upstream.close();
                dead.push(key);
                continue;
            }
            sock.set_nagle_enabled(!buf_cfg.tcp_nodelay);
            sock.set_ack_delay(if buf_cfg.tcp_nodelay {
                None
            } else {
                Some(smoltcp::time::Duration::from_millis(10))
            });

            // 1. Flush any backpressured RX chunk first; while full, stop reading from
            //    smoltcp so its TCP receive window shrinks and applies real backpressure.
            if let Some(chunk) = bridge.pending_rx.take() {
                match bridge.to_upstream.as_ref().map(|tx| tx.try_send(chunk)) {
                    Some(Ok(())) => {
                        bridge.rx_stalled.store(false, Ordering::Release);
                        moved = true;
                    }
                    Some(Err(mpsc::error::TrySendError::Full(chunk))) => {
                        bridge.rx_stalled.store(true, Ordering::Release);
                        bridge.pending_rx = Some(chunk);
                    }
                    Some(Err(mpsc::error::TrySendError::Closed(_))) | None => {
                        bridge.rx_stalled.store(false, Ordering::Release);
                        bridge.to_upstream = None;
                        bridge.upstream_closed = true;
                    }
                }
            }

            // 2. Drain smoltcp RX into upstream channel using a shared scratch buffer
            //    and exact-sized allocations so tiny packets never pin 16 KiB each.
            if bridge.pending_rx.is_none() {
                let mut closed = false;
                if let Some(tx) = bridge.to_upstream.as_ref() {
                    for _ in 0..MAX_RX_CHUNKS_PER_STEP {
                        if tx.is_closed() {
                            closed = true;
                            break;
                        }
                        if !sock.can_recv() {
                            break;
                        }
                        if tx.capacity() == 0 {
                            bridge.rx_stalled.store(true, Ordering::Release);
                            break;
                        }
                        let read_len =
                            buffer::adaptive_rx_read_len(sock.recv_queue(), self.rx_scratch.len());
                        let Ok(n) = sock.recv_slice(&mut self.rx_scratch[..read_len]) else {
                            break;
                        };
                        if n == 0 {
                            break;
                        }
                        let chunk = self.rx_scratch[..n].to_vec();
                        moved = true;
                        match tx.try_send(chunk) {
                            Ok(()) => {}
                            Err(mpsc::error::TrySendError::Full(chunk)) => {
                                bridge.rx_stalled.store(true, Ordering::Release);
                                bridge.pending_rx = Some(chunk);
                                break;
                            }
                            Err(mpsc::error::TrySendError::Closed(_)) => {
                                closed = true;
                                break;
                            }
                        }
                    }
                }
                if closed {
                    bridge.rx_stalled.store(false, Ordering::Release);
                    bridge.to_upstream = None;
                    bridge.upstream_closed = true;
                }
            }

            // 3. Propagate client FIN (half-close) once smoltcp RX and pending_rx are drained.
            let client_fin = matches!(
                sock.state(),
                TcpState::CloseWait
                    | TcpState::Closing
                    | TcpState::LastAck
                    | TcpState::TimeWait
                    | TcpState::Closed
            );
            if client_fin && bridge.pending_rx.is_none() && !sock.can_recv() {
                bridge.to_upstream = None;
            }

            // 4. Upstream channel -> elastic Tier-2 staging -> smoltcp TX
            while bridge.pending_tx.can_accept(&buf_cfg) {
                match bridge.from_upstream.try_recv() {
                    Ok(chunk) => {
                        bridge.pending_tx.push(&chunk, &buf_cfg, now);
                        moved = true;
                    }
                    Err(mpsc::error::TryRecvError::Empty) => break,
                    Err(mpsc::error::TryRecvError::Disconnected) => {
                        bridge.upstream_closed = true;
                        break;
                    }
                }
            }
            // Drain both slices of a wrapped VecDeque in the same step when socket buffer permits.
            while sock.can_send() && !bridge.pending_tx.is_empty() {
                let (head, _) = bridge.pending_tx.as_slices();
                match sock.send_slice(head) {
                    Ok(sent) if sent > 0 => {
                        bridge.pending_tx.drain_front(sent, now);
                        moved = true;
                    }
                    _ => break,
                }
            }
            let _ = bridge.pending_tx.maybe_shrink(&buf_cfg, now);
            if sock.state() == TcpState::Listen && bridge.created_at.elapsed() >= TCP_LISTEN_GRACE {
                sock.abort();
                dead.push(key);
                continue;
            }
            let drained = bridge.upstream_closed
                && bridge.pending_tx.is_empty()
                && bridge.from_upstream.is_empty();
            if drained && bridge.reset.load(Ordering::Acquire) {
                // Data already relayed goes out first; an app that stopped
                // reading only holds this back until the close grace ends.
                let closed_at = *bridge.closed_at.get_or_insert_with(Instant::now);
                if sock.send_queue() == 0 || closed_at.elapsed() >= TCP_CLOSE_GRACE {
                    sock.abort();
                    bridge.aborted = true;
                    moved = true;
                }
                continue;
            }
            if drained {
                let closed_at = *bridge.closed_at.get_or_insert_with(Instant::now);
                if sock.is_open() {
                    sock.close();
                    moved = true;
                }
                if closed_at.elapsed() >= TCP_CLOSE_GRACE {
                    sock.abort();
                    bridge.aborted = true;
                    moved = true;
                    continue;
                }
            }

            let rx_draining = bridge
                .to_upstream
                .as_ref()
                .is_some_and(|tx| !tx.is_closed())
                && (bridge.pending_rx.is_some() || sock.can_recv());
            if !rx_draining
                && (sock.state() == TcpState::Closed
                    || (bridge.upstream_closed && !sock.is_active()))
            {
                dead.push(key);
            }
        }

        for key in dead {
            if let Some(bridge) = self.tcp_sessions.remove(&key) {
                self.closed_grow_events = self
                    .closed_grow_events
                    .saturating_add(bridge.pending_tx.grow_events);
                self.closed_shrink_events = self
                    .closed_shrink_events
                    .saturating_add(bridge.pending_tx.shrink_events);
                self.sockets.remove(bridge.handle);
            }
        }
        moved
    }

    fn handle_udp_packet(
        &mut self,
        src: SocketAddr,
        dst: SocketAddr,
        dgram: InboundUdpDatagram,
        ctx: &Arc<EngineContext>,
        rt: &tokio::runtime::Handle,
    ) {
        let key = (src, dst);
        let dgram = if let Some(existing) = self.udp_sessions.get_mut(&key) {
            if !existing.is_dns_hijack
                && dgram.df_set
                && dgram.orig_len > usize::from(existing.effective_mtu)
            {
                if let Some(quote) = dgram.quote_for_icmp(src, dst) {
                    if let Some(icmp) = build_frag_needed(src, dst, &quote, existing.effective_mtu)
                    {
                        self.phy.tx_queue.push_back(icmp);
                    }
                }
                return;
            }
            let df_set = dgram.df_set;
            let orig_len = dgram.orig_len;
            let orig_prefix = dgram.orig_prefix;
            match existing.try_send(dst, dgram.payload) {
                Ok(()) => return,
                Err(payload) => {
                    self.udp_sessions.remove(&key);
                    InboundUdpDatagram {
                        payload,
                        df_set,
                        orig_len,
                        orig_prefix,
                    }
                }
            }
        } else {
            dgram
        };
        let dns_cfg = refresh_udp_policy(
            ctx,
            &mut self.udp_policy,
            &mut self.udp_sessions,
            &mut self.eim_transports,
            &mut self.udp_refused,
        );
        if let Some(waiting) = self.pending_udp.get_mut(&key) {
            if waiting.len() < PENDING_PACKETS {
                waiting.push(dgram);
            }
            return;
        }
        if let Some(&(at, send_unreachable)) = self.udp_refused.get(&key) {
            if at.elapsed() < UDP_REFUSED_FOR {
                if send_unreachable {
                    self.reject_datagram(key, &dgram.payload);
                }
                return;
            }
        }
        let limit = crate::limits::tun_udp_limit(ctx);
        if self.udp_sessions.len() + self.pending_udp.len() >= limit {
            crate::limits::note_limit_reached(ctx, "TUN", limit);
            return;
        }

        if dns_cfg.bypass_lan_multicast
            && (is_multicast_or_link_local(dst.ip())
                || super::broadcast::is_local_broadcast(dst.ip()))
        {
            return;
        }
        if !self.inline_owner_lookup {
            self.pending_udp.insert(key, vec![dgram]);
            self.queue_owner_lookup(TransportProtocol::Udp, key);
            return;
        }
        let owner = crate::process::lookup_udp_owner(src, dst);
        self.open_udp(key, owner, vec![dgram], ctx, rt);
    }

    /// Remember that a UDP flow is refused and tell the app, so that it falls
    /// back (a browser from QUIC to TCP) instead of waiting for an answer.
    fn refuse_udp(&mut self, key: FlowKey, first_payload: Option<&[u8]>, send_unreachable: bool) {
        self.udp_refused
            .insert(key, (Instant::now(), send_unreachable));
        if send_unreachable {
            if let Some(first) = first_payload {
                self.reject_datagram(key, first);
            }
        }
    }

    fn reject_datagram(&mut self, (src, dst): FlowKey, payload: &[u8]) {
        if let Some(reply) = build_port_unreachable(src, dst, payload) {
            self.phy.tx_queue.push_back(reply);
        }
    }

    /// Decide a new UDP flow once its app is known. A refusal is remembered
    /// for a while so later datagrams of the same flow are dropped cheaply.
    fn open_udp(
        &mut self,
        key: FlowKey,
        owner: Option<crate::process::RunningProcessInfo>,
        datagrams: Vec<InboundUdpDatagram>,
        ctx: &Arc<EngineContext>,
        rt: &tokio::runtime::Handle,
    ) {
        let first_payload = datagrams.first().map(|d| d.payload.clone());
        match start_udp_flow(
            key,
            owner,
            datagrams,
            ctx,
            rt,
            self.guard,
            &self.udp_reply_tx,
            &self.wake,
            &mut self.eim_transports,
        ) {
            UdpOutcome::Started {
                entry,
                icmp_packets,
            } => {
                self.udp_sessions.insert(key, *entry);
                self.phy.tx_queue.extend(icmp_packets);
            }
            UdpOutcome::PmtudOnly { icmp_packets } => {
                self.phy.tx_queue.extend(icmp_packets);
            }
            UdpOutcome::Refused { send_unreachable } => {
                self.refuse_udp(key, first_payload.as_deref(), send_unreachable);
            }
        }
    }

    /// Abort every live smoltcp TCP socket and flush RST segments so apps fail
    /// immediately on TUN stop instead of stalling until timeout.
    pub fn abort_all_tcp(&mut self, device: &dyn TunDevice) {
        for bridge in self.tcp_sessions.values() {
            let sock = self.sockets.get_mut::<SmolTcpSocket>(bridge.handle);
            sock.abort();
        }
        let now = self.smol_now();
        while self
            .iface
            .poll_egress(now, &mut self.phy, &mut self.sockets)
            != smoltcp::iface::PollResult::None
        {}
        while let Some(pkt) = self.phy.tx_queue.pop_front() {
            let _ = device.send(&pkt);
            self.phy.recycle(pkt);
        }
    }
}

/// Evaluate rules, FakeIP restoration, DNS hijack, DNS-over-TCP fallback,
/// PMTUD enforcement, and UDP policies for a newly observed UDP flow, then
/// attach it to a shared Full-Cone EIM transport (or dedicated DNS worker) on `rt`.
#[allow(clippy::too_many_arguments)]
pub(super) fn start_udp_flow(
    key: FlowKey,
    owner: Option<crate::process::RunningProcessInfo>,
    datagrams: Vec<InboundUdpDatagram>,
    ctx: &Arc<EngineContext>,
    rt: &tokio::runtime::Handle,
    guard: OutboundGuard,
    reply_tx: &mpsc::Sender<Vec<u8>>,
    wake: &Waker,
    eim_transports: &mut HashMap<EimTransportKey, EimTransportHandle>,
) -> UdpOutcome {
    start_udp_flow_with_dns(
        key,
        owner,
        datagrams,
        ctx,
        rt,
        guard,
        reply_tx,
        wake,
        eim_transports,
        crate::dns::current(),
    )
}

#[allow(clippy::too_many_arguments)]
fn start_udp_flow_with_dns(
    key: FlowKey,
    owner: Option<crate::process::RunningProcessInfo>,
    datagrams: Vec<InboundUdpDatagram>,
    ctx: &Arc<EngineContext>,
    rt: &tokio::runtime::Handle,
    guard: OutboundGuard,
    reply_tx: &mpsc::Sender<Vec<u8>>,
    wake: &Waker,
    eim_transports: &mut HashMap<EimTransportKey, EimTransportHandle>,
    dns_svc: Option<Arc<crate::dns::DnsService>>,
) -> UdpOutcome {
    let (src, dst) = key;
    let dns = ctx.dns_cfg.load_full();
    let (proc_pid, proc_name, proc_path) = owner_fields(owner);
    let snapshot = ctx.rules.snapshot();
    let is_dns_gateway =
        dst.port() == 53 && dns_svc.as_ref().is_some_and(|s| s.is_gateway(dst.ip()));
    let domain = if is_dns_gateway {
        None
    } else {
        match crate::dns::restore(dns_svc.as_deref(), dst.ip()) {
            crate::dns::FakeLookup::Domain(domain) => Some(domain),
            crate::dns::FakeLookup::Unmapped => {
                ctx.telemetry.mem_logs().push(
                    MemLogLevel::Warn,
                    MemLogCategory::Bypass,
                    "fakeip",
                    format!("TUN UDP refused unmapped FakeIP -> {dst}"),
                );
                return UdpOutcome::Refused {
                    send_unreachable: false,
                };
            }
            crate::dns::FakeLookup::NotFake => None,
        }
    };
    let eval_dst = if domain.is_some() {
        unspecified_peer(dst)
    } else {
        dst
    };
    let announced = (!is_dns_gateway
        && domain.is_none()
        && crate::sniff::wants_host(
            ctx,
            &snapshot,
            (proc_pid, &proc_name, &proc_path),
            dst,
            TransportProtocol::Udp,
        ))
    .then(|| {
        let payloads: Vec<Vec<u8>> = datagrams.iter().map(|d| d.payload.clone()).collect();
        crate::sniff::quic_host(&payloads).host()
    })
    .flatten();
    let shown_host = domain.as_deref().or(announced.as_deref());
    let (outcome, by_name) = crate::sniff::evaluate_named(
        ctx,
        &snapshot,
        (proc_pid, &proc_name, &proc_path),
        shown_host,
        eval_dst,
        TransportProtocol::Udp,
    );
    let hijack = dns_svc.filter(|_| dns_hijack_applies(&outcome, dst.port(), is_dns_gateway, &dns));
    let node = match &outcome.action {
        RuleAction::Proxy(id) => snapshot.lookup_route_for(id, TransportProtocol::Udp),
        _ => None,
    };
    let protection = ctx.protection.load_full();
    let nic = match &outcome.action {
        RuleAction::DirectNic(id) => Some(id.clone()),
        _ => outcome
            .via_nic
            .clone()
            .or_else(|| node.as_ref().and_then(|n| n.entry().bind_nic_id.clone())),
    };
    let action_blocked = matches!(
        outcome.action,
        RuleAction::Block | RuleAction::AdaptiveGroup { .. }
    ) || (is_dns_gateway && hijack.is_none());
    let proxy_unusable = hijack.is_none()
        && !action_blocked
        && matches!(outcome.action, RuleAction::Proxy(_))
        && !node
            .as_ref()
            .is_some_and(|route| dst.port() == 53 || route.carries_udp());
    let is_quic = datagrams
        .first()
        .is_some_and(|d| looks_like_quic_packet(&d.payload));
    let policy_block_reason = if hijack.is_none()
        && !action_blocked
        && !proxy_unusable
        && outcome.rule_source != RuleSource::LoopGuard
    {
        udp_policy_block_reason_for_payload(
            &protection,
            &dns,
            dst.port(),
            node.is_some(),
            Some(is_quic),
        )
    } else {
        None
    };

    let build_flow_record = || {
        let mut record = build_record_for_target(
            EngineMode::Tun,
            "tun-client",
            proc_pid,
            &proc_name,
            &proc_path,
            TransportProtocol::Udp,
            src,
            shown_host,
            dst,
            &outcome,
            nic.as_deref(),
        );
        if domain.is_none() {
            record.dst_ip = Some(dst.ip());
            record.is_ipv6 = dst.is_ipv6();
        }
        if policy_block_reason.is_some() {
            record.rule_source = RuleSource::UdpPolicy;
        }
        record
    };
    let log_proc = if proc_name.is_empty() {
        "tun"
    } else {
        &proc_name
    };

    if action_blocked {
        let flow = ctx.telemetry.begin_flow(
            build_flow_record(),
            outcome.eval_ns,
            &outcome.action,
            protection.handle_direct_connections,
        );
        flow.block();
        return UdpOutcome::Refused {
            send_unreachable: true,
        };
    }
    if proxy_unusable {
        let flow = ctx.telemetry.begin_flow(
            build_flow_record(),
            outcome.eval_ns,
            &outcome.action,
            protection.handle_direct_connections,
        );
        flow.block();
        ctx.telemetry.mem_logs().push(
            MemLogLevel::Warn,
            MemLogCategory::Bypass,
            log_proc,
            format!("TUN UDP proxy rejected -> {dst} (requires SOCKS5/Shadowsocks UDP)"),
        );
        return UdpOutcome::Refused {
            send_unreachable: true,
        };
    }
    if let Some(reason) = policy_block_reason {
        let flow = ctx.telemetry.begin_flow(
            build_flow_record(),
            outcome.eval_ns,
            &outcome.action,
            protection.handle_direct_connections,
        );
        flow.block();
        ctx.telemetry.mem_logs().push(
            MemLogLevel::Warn,
            MemLogCategory::Bypass,
            log_proc,
            format!("TUN UDP blocked by policy ({reason}) -> {dst}"),
        );
        return UdpOutcome::Refused {
            send_unreachable: true,
        };
    }

    let idle_timeout = Duration::from_secs(dns.udp_session_timeout_secs.clamp(1, 86_400));
    let fingerprint = eim::fingerprint_from_outcome(
        &snapshot,
        &protection,
        &dns,
        &outcome,
        by_name,
        domain.as_deref(),
        announced.as_deref(),
        dst,
        is_dns_gateway,
        hijack.is_some(),
        Some(is_quic),
    );

    if let Some(service) = hijack {
        let flow = ctx.telemetry.begin_flow(
            build_flow_record(),
            outcome.eval_ns,
            &outcome.action,
            protection.handle_direct_connections,
        );
        let (tx, rx) = mpsc::channel::<Vec<u8>>(EIM_CHANNEL_CAPACITY);
        for dgram in datagrams {
            let _ = tx.try_send(dgram.payload);
        }
        let reply_tx = reply_tx.clone();
        let wake = Arc::clone(wake);
        rt.spawn(async move {
            crate::dns::serve_datagrams(
                service,
                rx,
                idle_timeout,
                reply_tx,
                move |reply| build_udp_packet(dst, src, reply),
                move || wake(),
            )
            .await;
            flow.close();
        });
        return UdpOutcome::Started {
            entry: Box::new(UdpSessionEntry {
                channel: UdpSessionChannel::Dedicated(tx),
                owner: (proc_pid, proc_name, proc_path),
                domain,
                announced,
                fingerprint,
                effective_mtu: 1500,
                is_dns_hijack: true,
                is_quic,
                last_active: Instant::now(),
                idle_timeout,
            }),
            icmp_packets: Vec::new(),
        };
    }

    let effective_mtu = effective_udp_mtu_with_physical(
        &outcome.action,
        node.as_ref(),
        dst.is_ipv6(),
        guard.physical_mtu(dst.is_ipv6()),
    );
    let mut valid_payloads = Vec::with_capacity(datagrams.len());
    let mut icmp_packets = Vec::new();
    for dgram in datagrams {
        if !is_dns_gateway && dgram.df_set && dgram.orig_len > usize::from(effective_mtu) {
            if let Some(quote) = dgram.quote_for_icmp(src, dst) {
                if let Some(icmp) = build_frag_needed(src, dst, &quote, effective_mtu) {
                    icmp_packets.push(icmp);
                }
            }
        } else {
            valid_payloads.push(dgram.payload);
        }
    }
    if valid_payloads.is_empty() && !icmp_packets.is_empty() {
        snapshot.uncount(&outcome);
        return UdpOutcome::PmtudOnly { icmp_packets };
    }

    let flow = ctx.telemetry.begin_flow(
        build_flow_record(),
        outcome.eval_ns,
        &outcome.action,
        protection.handle_direct_connections,
    );

    let named = by_name && domain.is_none() && matches!(outcome.action, RuleAction::Proxy(_));
    let target_domain = domain
        .clone()
        .or_else(|| announced.clone().filter(|_| named));

    if let Some(outbound_key) = fingerprint.outbound_key.clone() {
        let transport_key = EimTransportKey {
            app_src: upstream::canonical(src),
            outbound: outbound_key.clone(),
        };
        let make_cfg = || EimTransportConfig {
            ctx: Arc::clone(ctx),
            app_src: upstream::canonical(src),
            outbound: outbound_key.clone(),
            action: outcome.action.clone(),
            node: node.clone(),
            nic: nic.clone(),
            nic_missing_policy: outcome.nic_missing_policy,
            guard,
            pid: proc_pid,
            process_name: proc_name.clone(),
            process_path: proc_path.clone(),
            idle_timeout,
            reply: EimReplySink::TunIp {
                tx: reply_tx.clone(),
                wake: Arc::clone(wake),
            },
            initial_dst: dst,
        };
        if eim_transports
            .get(&transport_key)
            .is_some_and(EimTransportHandle::is_closed)
        {
            eim_transports.remove(&transport_key);
        }
        if !eim_transports.contains_key(&transport_key) {
            eim_transports.insert(
                transport_key.clone(),
                eim::spawn_eim_transport(rt, make_cfg()),
            );
        }
        let is_fake_ip = domain.is_some();
        let mut payloads = valid_payloads.into_iter();
        let Some(first_payload) = payloads.next() else {
            flow.close();
            return UdpOutcome::PmtudOnly { icmp_packets };
        };
        let (alive, alive_guard) = eim::SubflowAlive::new();
        let first_pkt = EimOutboundPacket {
            orig_dst: dst,
            target_domain: target_domain.clone(),
            named,
            is_fake_ip,
            payload: first_payload,
            flow: Some(flow),
            alive: Some(alive_guard),
            effective_mtu,
        };
        let mut tx = eim_transports
            .get(&transport_key)
            .expect("transport inserted")
            .tx
            .clone();
        let first_res = eim_transports
            .get_mut(&transport_key)
            .expect("transport inserted")
            .try_send(first_pkt);
        let queued = match first_res {
            Ok(()) => true,
            Err(mpsc::error::TrySendError::Closed(EimCommand::Send(pkt))) => {
                // Respawn once if the pooled worker exited right before our first send.
                let mut fresh = eim::spawn_eim_transport(rt, make_cfg());
                tx = fresh.tx.clone();
                match fresh.try_send(pkt) {
                    Ok(()) => {
                        eim_transports.insert(transport_key.clone(), fresh);
                        true
                    }
                    Err(mpsc::error::TrySendError::Closed(EimCommand::Send(pkt)))
                    | Err(mpsc::error::TrySendError::Full(EimCommand::Send(pkt))) => {
                        eim_transports.remove(&transport_key);
                        if let Some(f) = pkt.flow {
                            f.close();
                        }
                        false
                    }
                    Err(mpsc::error::TrySendError::Closed(EimCommand::DropFlow(_)))
                    | Err(mpsc::error::TrySendError::Full(EimCommand::DropFlow(_))) => {
                        unreachable!()
                    }
                }
            }
            Err(mpsc::error::TrySendError::Full(EimCommand::Send(pkt))) => {
                if let Some(f) = pkt.flow {
                    f.close();
                }
                false
            }
            Err(mpsc::error::TrySendError::Closed(EimCommand::DropFlow(_)))
            | Err(mpsc::error::TrySendError::Full(EimCommand::DropFlow(_))) => unreachable!(),
        };
        if !queued {
            return UdpOutcome::PmtudOnly { icmp_packets };
        }
        if let Some(handle) = eim_transports.get_mut(&transport_key) {
            for payload in payloads {
                let pkt = EimOutboundPacket {
                    orig_dst: dst,
                    target_domain: target_domain.clone(),
                    named,
                    is_fake_ip,
                    payload,
                    flow: None,
                    alive: None,
                    effective_mtu,
                };
                if matches!(
                    handle.try_send(pkt),
                    Err(mpsc::error::TrySendError::Closed(_))
                ) {
                    break;
                }
            }
        }
        return UdpOutcome::Started {
            entry: Box::new(UdpSessionEntry {
                channel: UdpSessionChannel::Eim {
                    transport_key,
                    tx,
                    alive,
                },
                owner: (proc_pid, proc_name, proc_path),
                domain,
                announced: announced.filter(|_| named),
                fingerprint,
                effective_mtu,
                is_dns_hijack: false,
                is_quic,
                last_active: Instant::now(),
                idle_timeout,
            }),
            icmp_packets,
        };
    }

    // DNS-over-TCP fallback (port 53 behind a non-UDP proxy or proxy chain).
    let (tx, rx) = mpsc::channel::<Vec<u8>>(EIM_CHANNEL_CAPACITY);
    for payload in valid_payloads {
        let _ = tx.try_send(payload);
    }
    let reply_tx = reply_tx.clone();
    let req = UpstreamTarget {
        forwarded: None,
        ctx: Arc::clone(ctx),
        dst,
        domain: target_domain,
        named,
        pid: proc_pid,
        process_name: proc_name.clone(),
        process_path: proc_path.clone(),
        action: outcome.action,
        node,
        nic,
        nic_missing_policy: outcome.nic_missing_policy,
        guard,
        flow,
    };
    let wake = Arc::clone(wake);
    rt.spawn(async move {
        upstream::run_udp(
            req,
            src,
            idle_timeout,
            rx,
            upstream::UdpReply::IpPacket(reply_tx, wake),
        )
        .await;
    });
    UdpOutcome::Started {
        entry: Box::new(UdpSessionEntry {
            channel: UdpSessionChannel::Dedicated(tx),
            owner: (proc_pid, proc_name, proc_path),
            domain,
            announced: announced.filter(|_| named),
            fingerprint,
            effective_mtu,
            is_dns_hijack: false,
            is_quic,
            last_active: Instant::now(),
            idle_timeout,
        }),
        icmp_packets,
    }
}

/// Whether a UDP flow's rules may hinge on a host name that the datagrams so
/// far only begin to spell.
pub(super) fn hello_cut_short(
    ctx: &EngineContext,
    dst: SocketAddr,
    owner: Option<&crate::process::RunningProcessInfo>,
    datagrams: &[InboundUdpDatagram],
) -> bool {
    let payloads: Vec<Vec<u8>> = datagrams.iter().map(|d| d.payload.clone()).collect();
    crate::sniff::quic_host(&payloads) == crate::sniff::Found::More
        && known_only_by_address(dst)
        && crate::sniff::wants_host(
            ctx,
            &ctx.rules.snapshot(),
            crate::sniff::app_of(owner),
            dst,
            TransportProtocol::Udp,
        )
}

/// How an admitted TCP flow is served.
pub(super) enum TcpRoute {
    /// Answered by the built-in resolver.
    Dns(
        Arc<crate::dns::DnsService>,
        proxyfilter_core::telemetry::FlowGuard,
    ),
    Relay(Box<UpstreamTarget>),
}

/// Whether neither the built-in resolver nor FakeIP explains this address.
pub(super) fn known_only_by_address(dst: SocketAddr) -> bool {
    crate::dns::current().is_none_or(|dns| {
        !dns.is_gateway(dst.ip())
            && matches!(
                crate::dns::restore(Some(&dns), dst.ip()),
                crate::dns::FakeLookup::NotFake
            )
    })
}

/// Evaluate the rules for one TCP flow and open its record. `announced` is
/// the host name found in the first bytes, if any. `None` means the flow was
/// refused and recorded.
pub(super) fn decide_tcp(
    ctx: &Arc<EngineContext>,
    (src, dst): FlowKey,
    owner: Option<crate::process::RunningProcessInfo>,
    announced: Option<&str>,
    guard: OutboundGuard,
) -> Option<TcpRoute> {
    let (proc_pid, proc_name, proc_path) = owner_fields(owner);
    let snapshot = ctx.rules.snapshot();
    let dns_svc = crate::dns::current();
    // A DNS query aimed at the pool's reserved gateway address (.1 / ::1) is
    // answered locally instead of failing closed as an unmapped FakeIP.
    let is_dns_gateway =
        dst.port() == 53 && dns_svc.as_ref().is_some_and(|s| s.is_gateway(dst.ip()));
    // A FakeIP destination is restored to its domain before the rules run;
    // an address from the pool without a mapping must never be dialed.
    let domain = if is_dns_gateway {
        None
    } else {
        match crate::dns::restore(dns_svc.as_deref(), dst.ip()) {
            crate::dns::FakeLookup::Domain(domain) => Some(domain),
            crate::dns::FakeLookup::Unmapped => {
                ctx.telemetry.mem_logs().push(
                    MemLogLevel::Warn,
                    MemLogCategory::Bypass,
                    "fakeip",
                    format!("TUN TCP refused unmapped FakeIP -> {dst}"),
                );
                return None;
            }
            crate::dns::FakeLookup::NotFake => None,
        }
    };
    let eval_dst = if domain.is_some() {
        unspecified_peer(dst)
    } else {
        dst
    };
    let shown_host = domain.as_deref().or(announced);
    let (outcome, by_name) = crate::sniff::evaluate_named(
        ctx,
        &snapshot,
        (proc_pid, &proc_name, &proc_path),
        shown_host,
        eval_dst,
        TransportProtocol::Tcp,
    );
    let dns_cfg = ctx.dns_cfg.load();
    let hijack =
        dns_svc.filter(|_| dns_hijack_applies(&outcome, dst.port(), is_dns_gateway, &dns_cfg));
    let node = match &outcome.action {
        RuleAction::Proxy(id) => snapshot.lookup_route(id),
        _ => None,
    };
    let nic = match &outcome.action {
        RuleAction::DirectNic(id) => Some(id.clone()),
        _ => outcome
            .via_nic
            .clone()
            .or_else(|| node.as_ref().and_then(|n| n.entry().bind_nic_id.clone())),
    };

    let mut record = build_record_for_target(
        EngineMode::Tun,
        "tun-client",
        proc_pid,
        &proc_name,
        &proc_path,
        TransportProtocol::Tcp,
        src,
        shown_host,
        dst,
        &outcome,
        nic.as_deref(),
    );
    if domain.is_none() {
        record.dst_ip = Some(dst.ip());
        record.is_ipv6 = dst.is_ipv6();
    }
    let protection = ctx.protection.load_full();
    let flow = ctx.telemetry.begin_flow(
        record,
        outcome.eval_ns,
        &outcome.action,
        protection.handle_direct_connections,
    );

    let missing_proxy =
        hijack.is_none() && matches!(outcome.action, RuleAction::Proxy(_)) && node.is_none();
    if matches!(
        outcome.action,
        RuleAction::Block | RuleAction::AdaptiveGroup { .. }
    ) || missing_proxy
        || (is_dns_gateway && hijack.is_none())
    {
        if !flow.block() {
            // A resent SYN of an attempt already logged and counted.
            snapshot.uncount(&outcome);
            return None;
        }
        let shown_dst = match announced {
            Some(host) => format!("{host}:{}", dst.port()),
            None => dst.to_string(),
        };
        ctx.telemetry.mem_logs().push(
            MemLogLevel::Warn,
            MemLogCategory::Bypass,
            if proc_name.is_empty() {
                "tun"
            } else {
                &proc_name
            },
            format!("TUN TCP blocked -> {shown_dst} [{}]", outcome.rule_name),
        );
        return None;
    }
    if let Some(service) = hijack {
        return Some(TcpRoute::Dns(service, flow));
    }
    // A direct flow keeps the address the app chose.
    let named = by_name && domain.is_none() && matches!(outcome.action, RuleAction::Proxy(_));
    let domain = domain.or_else(|| announced.filter(|_| named).map(str::to_owned));
    Some(TcpRoute::Relay(Box::new(UpstreamTarget {
        forwarded: None,
        ctx: Arc::clone(ctx),
        dst,
        domain,
        named,
        pid: proc_pid,
        process_name: proc_name,
        process_path: proc_path,
        action: outcome.action,
        node,
        nic,
        nic_missing_policy: outcome.nic_missing_policy,
        guard,
        flow,
    })))
}

/// The RST|ACK a host sends when nothing accepts `syn`.
pub(crate) fn build_tcp_reset(syn: &[u8]) -> Option<Vec<u8>> {
    let parsed = parse_ip_packet(syn).filter(|p| p.proto == 6)?;
    let ip_header = if parsed.src.is_ipv4() {
        usize::from(syn[0] & 0x0f) * 4
    } else {
        40
    };
    let seq = u32::from_be_bytes(syn.get(ip_header + 4..ip_header + 8)?.try_into().ok()?);
    // SYN and FIN each take one sequence number.
    let used = parsed.payload.len() as u32
        + u32::from(parsed.tcp_flags & 0x02 != 0)
        + u32::from(parsed.tcp_flags & 0x01 != 0);
    let mut reply = match (parsed.src.ip(), parsed.dst.ip()) {
        (IpAddr::V4(app), IpAddr::V4(dst)) => {
            let mut p = vec![0u8; 40];
            p[0] = 0x45;
            p[2..4].copy_from_slice(&40u16.to_be_bytes());
            p[8] = 64;
            p[9] = 6;
            p[12..16].copy_from_slice(&dst.octets());
            p[16..20].copy_from_slice(&app.octets());
            p
        }
        (IpAddr::V6(app), IpAddr::V6(dst)) => {
            let mut p = vec![0u8; 60];
            p[0] = 0x60;
            p[4..6].copy_from_slice(&20u16.to_be_bytes());
            p[6] = 6;
            p[7] = 64;
            p[8..24].copy_from_slice(&dst.octets());
            p[24..40].copy_from_slice(&app.octets());
            p
        }
        _ => return None,
    };
    let at = reply.len() - 20;
    reply[at..at + 2].copy_from_slice(&parsed.dst.port().to_be_bytes());
    reply[at + 2..at + 4].copy_from_slice(&parsed.src.port().to_be_bytes());
    reply[at + 8..at + 12].copy_from_slice(&seq.wrapping_add(used).to_be_bytes());
    reply[at + 12] = 0x50;
    reply[at + 13] = 0x14; // RST | ACK
    crate::windivert_engine::nat::recalc_checksums(&mut reply).then_some(reply)
}

/// DNS sent into the tunnel is answered by the built-in resolver unless a rule
/// blocks it or the sender is exempt (proxy cores, our own process).
pub(super) fn dns_hijack_applies(
    outcome: &MatchOutcome,
    port: u16,
    // The query is addressed to the resolver itself.
    to_resolver: bool,
    dns: &DnsAndLeakConfig,
) -> bool {
    let dns_client =
        || outcome.rule_name == proxyfilter_core::AutoBypassReason::DnsCacheLoop.labels().0;
    port == 53
        && !matches!(
            outcome.action,
            RuleAction::Block | RuleAction::AdaptiveGroup { .. }
        )
        // The loop guard keeps our own programs and the DNS Client service out
        // of the hijack. A query sent to the resolver can only be answered by
        // it, and taking over system DNS means answering the service too.
        && (outcome.rule_source != RuleSource::LoopGuard
            || to_resolver
            || (dns.takes_over_system_dns() && dns_client()))
}

/// Mask out a FakeIP address while keeping the family and port so CIDR rules
/// on the pool range do not shadow rules matching the restored domain.
pub(super) fn unspecified_peer(dst: SocketAddr) -> SocketAddr {
    let ip = if dst.is_ipv6() {
        IpAddr::V6(Ipv6Addr::UNSPECIFIED)
    } else {
        IpAddr::V4(Ipv4Addr::UNSPECIFIED)
    };
    SocketAddr::new(ip, dst.port())
}

pub(crate) fn udp_policy_block_reason(
    protection: &AdvancedProtectionConfig,
    dns: &DnsAndLeakConfig,
    port: u16,
    proxied: bool,
) -> Option<&'static str> {
    udp_policy_block_reason_for_payload(protection, dns, port, proxied, None)
}

/// Evaluate global UDP and QUIC policies, optionally restricting port-443
/// QUIC rules (`BlockQuic443OnRuleMatch`, `quic_policy`) to payloads identified
/// as QUIC (`is_quic = Some(true)`). Passing `None` preserves port-level checks.
pub(crate) fn udp_policy_block_reason_for_payload(
    protection: &AdvancedProtectionConfig,
    dns: &DnsAndLeakConfig,
    port: u16,
    proxied: bool,
    is_quic: Option<bool>,
) -> Option<&'static str> {
    let quic_match = port == 443 && is_quic.unwrap_or(true);
    let udp_reason = match protection.udp_policy {
        UdpPolicy::FollowRules => None,
        UdpPolicy::BlockAllUdpOnRuleMatch => Some("udp_policy=BlockAllUdpOnRuleMatch"),
        UdpPolicy::BlockQuic443OnRuleMatch if quic_match => {
            Some("udp_policy=BlockQuic443OnRuleMatch")
        }
        UdpPolicy::BlockQuic443OnRuleMatch => None,
        UdpPolicy::BypassUdp if proxied => Some("udp_policy=BypassUdp"),
        UdpPolicy::BypassUdp => None,
        UdpPolicy::ProxyUdpViaSocks5 if !proxied => Some("udp_policy=ProxyUdpViaSocks5"),
        UdpPolicy::ProxyUdpViaSocks5 => None,
    };
    if udp_reason.is_some() {
        return udp_reason;
    }
    if quic_match {
        return match dns.quic_policy {
            QuicFallbackPolicy::FollowRules => None,
            QuicFallbackPolicy::DropUdp443ToForceTcp => Some("quic_policy=DropUdp443ToForceTcp"),
            QuicFallbackPolicy::ProxyOverSocks5Udp if !proxied => {
                Some("quic_policy=ProxyOverSocks5Udp")
            }
            QuicFallbackPolicy::ProxyOverSocks5Udp => None,
            QuicFallbackPolicy::DirectUdp if proxied => Some("quic_policy=DirectUdp"),
            QuicFallbackPolicy::DirectUdp => None,
        };
    }
    None
}

#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
pub(crate) fn udp_policy_rejects(
    protection: &AdvancedProtectionConfig,
    dns: &DnsAndLeakConfig,
    port: u16,
    proxied: bool,
) -> bool {
    udp_policy_block_reason(protection, dns, port, proxied).is_some()
}

/// Unpack an owner for records and rules; an unknown app has pid 0 and no name.
pub(super) fn owner_fields(
    owner: Option<crate::process::RunningProcessInfo>,
) -> (u32, String, String) {
    match owner {
        Some(p) => (p.pid, p.name, p.path),
        None => (0, String::new(), String::new()),
    }
}

#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn evaluate_flow(
    dns: &DnsAndLeakConfig,
    snapshot: &CompiledRuleSnapshot,
    guard: &crate::LoopGuard,
    (proc_pid, proc_name, proc_path): (u32, &str, &str),
    dst: SocketAddr,
    proto: TransportProtocol,
) -> MatchOutcome {
    evaluate_flow_target(
        dns,
        snapshot,
        guard,
        (proc_pid, proc_name, proc_path),
        None,
        dst,
        proto,
    )
}

pub(crate) fn evaluate_flow_target(
    dns: &DnsAndLeakConfig,
    snapshot: &CompiledRuleSnapshot,
    guard: &crate::LoopGuard,
    proc_info: (u32, &str, &str),
    domain: Option<&str>,
    dst: SocketAddr,
    proto: TransportProtocol,
) -> MatchOutcome {
    eval_flow_target(dns, snapshot, guard, proc_info, domain, dst, proto, true)
}

/// Evaluate the same query as [`evaluate_flow_target`] without bumping hit counters
/// or advancing round-robin load-balance cursors.
pub(crate) fn preview_flow_target(
    dns: &DnsAndLeakConfig,
    snapshot: &CompiledRuleSnapshot,
    guard: &crate::LoopGuard,
    proc_info: (u32, &str, &str),
    domain: Option<&str>,
    dst: SocketAddr,
    proto: TransportProtocol,
) -> MatchOutcome {
    eval_flow_target(dns, snapshot, guard, proc_info, domain, dst, proto, false)
}

/// This process, or another one of the same program: with the boot service
/// running the engine, the window is a second process of it.
fn is_own_program(pid: u32, path: &str) -> bool {
    static EXE: std::sync::OnceLock<Option<std::path::PathBuf>> = std::sync::OnceLock::new();
    if pid != 0 && pid == std::process::id() {
        return true;
    }
    let exe = EXE.get_or_init(|| std::env::current_exe().ok());
    exe.as_deref().and_then(|p| p.to_str()).is_some_and(|exe| {
        if cfg!(windows) {
            exe.eq_ignore_ascii_case(path)
        } else {
            exe == path
        }
    })
}

#[allow(clippy::too_many_arguments)]
fn eval_flow_target(
    dns: &DnsAndLeakConfig,
    snapshot: &CompiledRuleSnapshot,
    guard: &crate::LoopGuard,
    (proc_pid, proc_name, proc_path): (u32, &str, &str),
    domain: Option<&str>,
    dst: SocketAddr,
    proto: TransportProtocol,
    count: bool,
) -> MatchOutcome {
    // Captured connections of our own process (probes, update checks) reach
    // the policy only through engines that cannot skip a process at the hook
    // (TUN, nftables, pf); they always go direct. Mixed requests are explicit
    // and follow the rules.
    let own = is_own_program(proc_pid, proc_path)
        .then_some(proxyfilter_core::AutoBypassReason::OwnProcess);
    if let Some(reason) = own {
        let (rule_name, _) = reason.labels();
        return MatchOutcome {
            rule_id: "auto-bypass".into(),
            rule_name: rule_name.into(),
            rule_source: RuleSource::LoopGuard,
            action: RuleAction::Direct,
            via_nic: None,
            nic_missing_policy: Default::default(),
            eval_ns: 0,
        };
    }
    let query = FlowQuery {
        process_name: proc_name,
        process_path: proc_path,
        dst_domain: domain,
        dst_ip: (!dst.ip().is_unspecified()).then(|| dst.ip().to_canonical()),
        dst_port: dst.port(),
        protocol: proto,
    };
    if let Some(kind) =
        guard.auto_bypass_kind(dns, snapshot, proc_pid, proc_name, proc_path, dst.port())
    {
        if kind == crate::loop_guard::AutoBypassKind::DnsCacheLoop {
            let (rule_name, _) = kind.reason().labels();
            return MatchOutcome {
                rule_id: "auto-bypass".into(),
                rule_name: rule_name.into(),
                rule_source: RuleSource::LoopGuard,
                action: RuleAction::Direct,
                via_nic: None,
                nic_missing_policy: Default::default(),
                eval_ns: 0,
            };
        }
        let preview = snapshot.preview(&query);
        if crate::LoopGuard::bypass_applies(kind, snapshot, &preview) {
            let (rule_name, _) = kind.reason().labels();
            return MatchOutcome {
                rule_id: "auto-bypass".into(),
                rule_name: rule_name.into(),
                rule_source: RuleSource::LoopGuard,
                action: RuleAction::Direct,
                via_nic: None,
                nic_missing_policy: Default::default(),
                eval_ns: 0,
            };
        }
        return if count {
            snapshot.evaluate(&query)
        } else {
            preview
        };
    }
    if count {
        snapshot.evaluate(&query)
    } else {
        snapshot.preview(&query)
    }
}

#[allow(clippy::too_many_arguments)]
#[cfg_attr(not(test), allow(dead_code))]
fn build_record(
    pid: u32,
    proc_name: &str,
    proc_path: &str,
    protocol: TransportProtocol,
    src: SocketAddr,
    dst: SocketAddr,
    outcome: &MatchOutcome,
    nic: Option<&str>,
) -> ConnectionRecord {
    build_record_for(
        EngineMode::Tun,
        "tun-client",
        pid,
        proc_name,
        proc_path,
        protocol,
        src,
        dst,
        outcome,
        nic,
    )
}

/// One connection record for any engine that sees the app's own endpoints.
#[allow(clippy::too_many_arguments)]
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn build_record_for(
    mode: EngineMode,
    unknown_name: &str,
    pid: u32,
    proc_name: &str,
    proc_path: &str,
    protocol: TransportProtocol,
    src: SocketAddr,
    dst: SocketAddr,
    outcome: &MatchOutcome,
    nic: Option<&str>,
) -> ConnectionRecord {
    build_record_for_target(
        mode,
        unknown_name,
        pid,
        proc_name,
        proc_path,
        protocol,
        src,
        None,
        dst,
        outcome,
        nic,
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn build_record_for_target(
    mode: EngineMode,
    unknown_name: &str,
    pid: u32,
    proc_name: &str,
    proc_path: &str,
    protocol: TransportProtocol,
    src: SocketAddr,
    domain: Option<&str>,
    dst: SocketAddr,
    outcome: &MatchOutcome,
    nic: Option<&str>,
) -> ConnectionRecord {
    ConnectionRecord {
        id: next_tun_conn_id(),
        timestamp_ms: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64,
        pid,
        process_name: if proc_name.is_empty() {
            unknown_name.to_owned()
        } else {
            proc_name.to_owned()
        },
        process_path: proc_path.to_owned(),
        protocol,
        is_ipv6: domain.is_none() && dst.is_ipv6(),
        src_addr: src.to_string(),
        dst_host: domain
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| dst.ip().to_string()),
        dst_ip: domain.is_none().then(|| dst.ip()),
        dst_port: dst.port(),
        rule_name: outcome.rule_name.clone(),
        rule_source: outcome.rule_source,
        action_label: outcome.action.summary(),
        engine_used: mode,
        nic_name: nic.unwrap_or("System").to_owned(),
        up_bytes: 0,
        down_bytes: 0,
        rtt_ms: 0,
        lifetime_ms: 0,
        state: ConnectionState::Active,
        failure: None,
    }
}

/// Drive `TunStack` in a dedicated loop until `shutdown` becomes `true`.
pub fn run_stack_loop(
    device: Arc<dyn TunDevice>,
    cfg: TunConfig,
    ctx_swap: Arc<ArcSwap<EngineContext>>,
    mut shutdown: tokio::sync::watch::Receiver<bool>,
    rt: tokio::runtime::Handle,
) -> Option<proxyfilter_core::issue::Issue> {
    let mut stack = TunStack::new(&cfg);
    stack.wake = device.waker();
    let mut cached_ctx = ctx_swap.load_full();
    let mut last_policy_check = Instant::now();
    let mut last_udp_reap = last_policy_check;
    let mut polling = Polling::new(last_policy_check);
    let mut fault = None;
    while !*shutdown.borrow_and_update() {
        let current = ctx_swap.load();
        let ctx_changed = !Arc::ptr_eq(&current, &cached_ctx);
        if ctx_changed {
            cached_ctx = Arc::clone(&current);
        }
        drop(current);
        if device.displaced() {
            cached_ctx.telemetry.mem_logs().push(
                MemLogLevel::Error,
                MemLogCategory::Error,
                "tun",
                proxyfilter_core::issue::Issue::TunRival.to_string(),
            );
            fault = Some(proxyfilter_core::issue::Issue::TunRival);
            break;
        }
        if let Some(notice) = device.take_egress_notice() {
            cached_ctx.telemetry.mem_logs().push(
                MemLogLevel::Info,
                MemLogCategory::Engine,
                "tun",
                notice,
            );
        }
        let now = Instant::now();
        let refresh_policy = ctx_changed
            || now.saturating_duration_since(last_policy_check) >= POLICY_REFRESH_INTERVAL;
        let reap_udp = now.saturating_duration_since(last_udp_reap) >= UDP_REAP_INTERVAL;
        if refresh_policy {
            last_policy_check = now;
        }
        if reap_udp {
            last_udp_reap = now;
        }
        let count = stack.step_inner(device.as_ref(), &cached_ctx, &rt, refresh_policy, reap_udp);
        let after = Instant::now();
        polling.saw(count, after);
        if count == 0 {
            let wait = if stack.has_pending() || stack.has_active_tcp() {
                1
            } else {
                5
            };
            match polling.action(after) {
                PollAction::Spin => {
                    let mut got_work = false;
                    while polling.action(Instant::now()) == PollAction::Spin {
                        if shutdown.has_changed().unwrap_or(true) {
                            break;
                        }
                        for _ in 0..16 {
                            std::hint::spin_loop();
                        }
                        let got = stack.step_inner(device.as_ref(), &cached_ctx, &rt, false, false);
                        if got > 0 {
                            polling.saw(got, Instant::now());
                            got_work = true;
                            break;
                        }
                    }
                    if got_work {
                        continue;
                    }
                    if !shutdown.has_changed().unwrap_or(true) {
                        match polling.action(Instant::now()) {
                            PollAction::Yield => std::thread::yield_now(),
                            PollAction::Sleep => {
                                device.wait_readable(Duration::from_millis(wait));
                            }
                            PollAction::Spin => {}
                        }
                    }
                }
                PollAction::Yield => {
                    std::thread::yield_now();
                }
                PollAction::Sleep => {
                    device.wait_readable(Duration::from_millis(wait));
                }
            }
        }
    }
    stack.abort_all_tcp(device.as_ref());
    fault
}

/// Test-only helpers shared with the IPv6 regression module. They build raw
/// packets and contexts without touching host state.
#[cfg(test)]
pub(crate) mod tests_support {
    use super::*;
    use crate::{EngineContext, LoopGuard};
    use proxyfilter_core::{RuleEngine, TelemetryStore};

    /// Build an EngineContext with the requested IPv6 opt-in flag. New fields
    /// added by integrators (for example `port`) default to inert values here.
    pub(crate) fn make_test_context(
        default_action: RuleAction,
        dns_cfg: DnsAndLeakConfig,
        ipv6: bool,
    ) -> Arc<EngineContext> {
        Arc::new(EngineContext {
            rules: Arc::new(RuleEngine::new(vec![], vec![], default_action)),
            telemetry: Arc::new(TelemetryStore::new()),
            loop_guard: Arc::new(LoopGuard::new()),
            dns_cfg: Arc::new(ArcSwap::from_pointee(dns_cfg)),
            protection: Arc::new(ArcSwap::from_pointee(AdvancedProtectionConfig::default())),
            mixed_listen_addr: "127.0.0.1:0".into(),
            tun_name: "mock-tun0".into(),
            tun_mtu: 1500,
            tun_ipv6: ipv6,
            port: None,
            stack: Default::default(),
        })
    }

    /// Build a deterministic IPv6 TCP packet with a valid checksum.
    pub(crate) fn build_ipv6_tcp_packet(
        src: SocketAddr,
        dst: SocketAddr,
        payload: &[u8],
        flags: u8,
    ) -> Vec<u8> {
        let (sip, dip) = match (src, dst) {
            (SocketAddr::V6(s), SocketAddr::V6(d)) => (s.ip().to_owned(), d.ip().to_owned()),
            _ => panic!("IPv6 endpoints required"),
        };
        let tcp_len = 20 + payload.len();
        let mut pkt = vec![0u8; 40 + tcp_len];
        pkt[0] = 0x60;
        pkt[4..6].copy_from_slice(&(tcp_len as u16).to_be_bytes());
        pkt[6] = 6; // TCP
        pkt[7] = 64;
        pkt[8..24].copy_from_slice(&sip.octets());
        pkt[24..40].copy_from_slice(&dip.octets());
        pkt[40..42].copy_from_slice(&src.port().to_be_bytes());
        pkt[42..44].copy_from_slice(&dst.port().to_be_bytes());
        pkt[44..48].copy_from_slice(&1000u32.to_be_bytes()); // seq
        pkt[52] = 0x50; // data offset 5
        pkt[53] = flags;
        pkt[54..56].copy_from_slice(&65535u16.to_be_bytes()); // window
        pkt[60..60 + payload.len()].copy_from_slice(payload);
        let mut pseudo = 0u32;
        for c in sip.octets().as_chunks::<2>().0 {
            pseudo += u32::from(u16::from_be_bytes(*c));
        }
        for c in dip.octets().as_chunks::<2>().0 {
            pseudo += u32::from(u16::from_be_bytes(*c));
        }
        pseudo += 6u32 + tcp_len as u32;
        let csum = internet_checksum(pseudo, &pkt[40..]);
        pkt[56..58].copy_from_slice(&csum.to_be_bytes());
        pkt
    }

    pub(crate) fn craft_ipv6_tcp_syn(
        src: Ipv6Addr,
        sport: u16,
        dst: Ipv6Addr,
        dport: u16,
    ) -> Vec<u8> {
        build_ipv6_tcp_packet(
            SocketAddr::from((src, sport)),
            SocketAddr::from((dst, dport)),
            b"",
            0x02,
        )
    }

    pub(crate) fn build_ipv6_record(dst: SocketAddr, outcome: &MatchOutcome) -> ConnectionRecord {
        build_record(
            0,
            "",
            "",
            TransportProtocol::Tcp,
            SocketAddr::from((Ipv6Addr::LOCALHOST, 53_000u16)),
            dst,
            outcome,
            None,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mixed::udp::wire;
    use crate::tun::device::MockTunDevice;
    use crate::LoopGuard;
    use proxyfilter_core::ProxyProtocol;
    use proxyfilter_core::{ProxyNode, RuleEngine, TelemetryStore};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::{TcpListener, UdpSocket};

    fn make_ctx_with(
        proxies: Vec<ProxyNode>,
        default_action: RuleAction,
        dns_cfg: DnsAndLeakConfig,
        protection: AdvancedProtectionConfig,
    ) -> Arc<EngineContext> {
        Arc::new(EngineContext {
            rules: Arc::new(RuleEngine::new(vec![], proxies, default_action)),
            telemetry: Arc::new(TelemetryStore::new()),
            loop_guard: Arc::new(LoopGuard::new()),
            dns_cfg: Arc::new(ArcSwap::from_pointee(dns_cfg)),
            protection: Arc::new(ArcSwap::from_pointee(protection)),
            mixed_listen_addr: "127.0.0.1:0".into(),
            tun_name: "mock-tun0".into(),
            tun_mtu: 1500,
            tun_ipv6: false,
            port: None,
            stack: Default::default(),
        })
    }

    fn make_ctx(default_action: RuleAction, dns_cfg: DnsAndLeakConfig) -> Arc<EngineContext> {
        make_ctx_with(
            vec![],
            default_action,
            dns_cfg,
            AdvancedProtectionConfig::default(),
        )
    }

    #[test]
    fn a_query_from_the_dns_client_is_answered_when_nothing_else_can_or_when_asked() {
        let mut dns = DnsAndLeakConfig::default();
        dns.server.enabled = true;
        let ctx = make_ctx(RuleAction::Direct, dns.clone());
        let snapshot = ctx.rules.snapshot();
        let from_dns_client = |server: &str| {
            preview_flow_target(
                &dns,
                &snapshot,
                &ctx.loop_guard,
                (900, "svchost.exe", r"C:\Windows\System32\svchost.exe"),
                None,
                server.parse().unwrap(),
                TransportProtocol::Udp,
            )
        };
        // By default the service's own queries go where it sent them.
        let elsewhere = from_dns_client("8.8.8.8:53");
        assert!(!dns_hijack_applies(&elsewhere, 53, false, &dns));
        // Sent to the built-in resolver, only the resolver can answer.
        let to_resolver = from_dns_client("198.18.0.1:53");
        assert!(dns_hijack_applies(&to_resolver, 53, true, &dns));
        // Taking over system DNS answers the service wherever it asks.
        let mut takeover = dns.clone();
        takeover.server.takeover_system_dns = true;
        assert!(dns_hijack_applies(&elsewhere, 53, false, &takeover));
        // Without the built-in resolver the switch does nothing.
        takeover.server.enabled = false;
        assert!(!dns_hijack_applies(&elsewhere, 53, false, &takeover));
    }

    fn proxy_node(
        id: &str,
        protocol: ProxyProtocol,
        addr: SocketAddr,
        supports_udp: bool,
    ) -> ProxyNode {
        ProxyNode {
            ipsec_psk: None,
            id: id.into(),
            name: id.into(),
            protocol,
            host: addr.ip().to_string(),
            port: addr.port(),
            username: None,
            password: None,
            cipher: None,
            tls_skip_verify: false,
            tls_fragment: false,
            supports_udp,
            bind_nic_id: None,
            dns: Vec::new(),
            latency_ms: None,
            healthy: true,
            tags: vec![],
        }
    }

    fn new_client_iface(ip: Ipv4Addr, gw: Ipv4Addr) -> (QueuePhy, Interface) {
        let mut phy = QueuePhy::new(1500);
        let mut cfg = IfaceConfig::new(HardwareAddress::Ip);
        cfg.random_seed = 0x1234_5678_9abc_def0;
        let mut iface = Interface::new(cfg, &mut phy, SmolInstant::from_millis(0));
        iface.update_ip_addrs(|addrs| {
            let _ = addrs.push(IpCidr::new(IpAddress::Ipv4(ip), 16));
        });
        let _ = iface.routes_mut().add_default_ipv4_route(gw);
        (phy, iface)
    }

    fn craft_ipv4_tcp_syn(src: Ipv4Addr, sport: u16, dst: Ipv4Addr, dport: u16) -> Vec<u8> {
        let mut pkt = vec![0u8; 40];
        pkt[0] = 0x45;
        pkt[2..4].copy_from_slice(&40u16.to_be_bytes());
        pkt[8] = 64;
        pkt[9] = 6; // TCP
        pkt[12..16].copy_from_slice(&src.octets());
        pkt[16..20].copy_from_slice(&dst.octets());
        let ip_csum = internet_checksum(0, &pkt[..20]);
        pkt[10..12].copy_from_slice(&ip_csum.to_be_bytes());

        pkt[20..22].copy_from_slice(&sport.to_be_bytes());
        pkt[22..24].copy_from_slice(&dport.to_be_bytes());
        pkt[24..28].copy_from_slice(&1000u32.to_be_bytes()); // seq
        pkt[32] = 0x50; // data offset = 5 (20 bytes)
        pkt[33] = 0x02; // SYN
        pkt[34..36].copy_from_slice(&65535u16.to_be_bytes()); // window

        let mut pseudo = 0u32;
        for c in src.octets().as_chunks::<2>().0 {
            pseudo += u32::from(u16::from_be_bytes(*c));
        }
        for c in dst.octets().as_chunks::<2>().0 {
            pseudo += u32::from(u16::from_be_bytes(*c));
        }
        pseudo += 6u32 + 20u32;
        let tcp_csum = internet_checksum(pseudo, &pkt[20..40]);
        pkt[36..38].copy_from_slice(&tcp_csum.to_be_bytes());
        pkt
    }

    #[tokio::test]
    async fn smoltcp_responds_syn_ack_for_allowed_tcp_flow() {
        let cfg = TunConfig::default();
        let mock = MockTunDevice::new(1500);
        let ctx = make_ctx(RuleAction::Direct, DnsAndLeakConfig::default());
        let mut stack = TunStack::new(&cfg);

        let syn = craft_ipv4_tcp_syn(
            Ipv4Addr::new(198, 18, 0, 2),
            51234,
            Ipv4Addr::new(198, 18, 0, 99),
            443,
        );
        mock.inject_from_host(syn);
        stack.step(&mock, &ctx, &tokio::runtime::Handle::current());

        let reply = mock.take_to_host().expect("smoltcp must emit SYN-ACK");
        let parsed = parse_ip_packet(&reply).unwrap();
        assert_eq!(parsed.proto, 6);
        assert_eq!(parsed.src, SocketAddr::from(([198, 18, 0, 99], 443)));
        assert_eq!(parsed.dst, SocketAddr::from(([198, 18, 0, 2], 51234)));
        assert_eq!(parsed.tcp_flags & 0x12, 0x12, "SYN+ACK flags must be set");
    }

    /// `reply` must be the reset a host sends for `syn`: endpoints swapped,
    /// the SYN acknowledged, checksums valid.
    #[test]
    fn port_unreachable_quotes_the_refused_datagram_with_valid_checksums() {
        let app = SocketAddr::from(([198, 18, 0, 2], 40000));
        let dst = SocketAddr::from(([203, 0, 113, 10], 443));
        let reply = build_port_unreachable(app, dst, b"hello").unwrap();
        let ip = Ipv4Packet::new_checked(&reply[..]).unwrap();
        assert!(ip.verify_checksum());
        assert_eq!((reply[9], reply[20], reply[21]), (1, 3, 3));
        assert_eq!(&reply[12..16], [203, 0, 113, 10]);
        assert_eq!(&reply[16..20], [198, 18, 0, 2]);
        assert_eq!(internet_checksum(0, &reply[20..]), 0);
        assert_eq!(reply[28..], build_udp_packet(app, dst, b"hello").unwrap());
        let long = build_port_unreachable(app, dst, &[0; 4000]).unwrap();
        assert_eq!(long.len(), 576);

        let app: SocketAddr = "[fdfe::2]:40000".parse().unwrap();
        let dst: SocketAddr = "[2001:db8::1]:443".parse().unwrap();
        let reply = build_port_unreachable(app, dst, b"hello").unwrap();
        assert_eq!((reply[6], reply[40], reply[41]), (58, 1, 4));
        let pseudo: u32 = reply[8..40]
            .chunks(2)
            .map(|c| u32::from(u16::from_be_bytes([c[0], c[1]])))
            .sum::<u32>()
            + 58
            + (reply.len() - 40) as u32;
        assert_eq!(internet_checksum(pseudo, &reply[40..]), 0);
    }

    fn assert_reset(reply: &[u8], syn: &[u8]) {
        let (r, s) = (
            parse_ip_packet(reply).unwrap(),
            parse_ip_packet(syn).unwrap(),
        );
        assert_eq!((r.src, r.dst, r.proto), (s.dst, s.src, 6));
        assert_eq!(r.tcp_flags, 0x14);
        assert!(r.payload.is_empty());
        let ip = Ipv4Packet::new_checked(reply).unwrap();
        assert!(ip.verify_checksum());
        let tcp = TcpPacket::new_checked(ip.payload()).unwrap();
        assert!(tcp.verify_checksum(&ip.src_addr().into(), &ip.dst_addr().into()));
        let asked = Ipv4Packet::new_checked(syn).unwrap();
        let asked = TcpPacket::new_checked(asked.payload()).unwrap();
        assert_eq!(tcp.ack_number(), asked.seq_number() + 1);
    }

    /// The app's ACK of `syn_ack`, carrying `payload`.
    fn first_data(syn_ack: &[u8], payload: &[u8]) -> Vec<u8> {
        let from = Ipv4Packet::new_checked(syn_ack).unwrap();
        let seen = TcpPacket::new_checked(from.payload()).unwrap();
        let mut pkt = vec![0u8; 40 + payload.len()];
        pkt[40..].copy_from_slice(payload);
        let mut ip = Ipv4Packet::new_unchecked(&mut pkt[..]);
        ip.set_version(4);
        ip.set_header_len(20);
        ip.set_total_len(40 + payload.len() as u16);
        ip.set_hop_limit(64);
        ip.set_next_header(smoltcp::wire::IpProtocol::Tcp);
        ip.set_src_addr(from.dst_addr());
        ip.set_dst_addr(from.src_addr());
        ip.fill_checksum();
        let mut tcp = TcpPacket::new_unchecked(ip.payload_mut());
        tcp.set_src_port(seen.dst_port());
        tcp.set_dst_port(seen.src_port());
        tcp.set_seq_number(seen.ack_number());
        tcp.set_ack_number(seen.seq_number() + 1);
        tcp.set_header_len(20);
        tcp.set_ack(true);
        tcp.set_psh(true);
        tcp.set_window_len(65_535);
        tcp.fill_checksum(&from.dst_addr().into(), &from.src_addr().into());
        pkt
    }

    /// A rule for a name cannot be decided at the SYN; it is once the first
    /// bytes arrive, before anything is dialed.
    #[tokio::test]
    async fn a_domain_rule_blocks_the_connection_when_its_name_arrives() {
        let upstream = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = upstream.local_addr().unwrap().port();
        let ctx = make_ctx(RuleAction::Direct, DnsAndLeakConfig::default());
        let rule = proxyfilter_core::RoutingRule {
            id: "d".into(),
            name: "d".into(),
            enabled: true,
            domains: vec!["*.blocked.test".into()],
            action: RuleAction::Block,
            ..Default::default()
        };
        ctx.rules.hot_reload(vec![rule], vec![], RuleAction::Direct);
        let mock = MockTunDevice::new(1500);
        let mut stack = TunStack::new(&TunConfig::default());
        let handle = tokio::runtime::Handle::current();
        for (sport, host, refused) in [
            (51_301, "www.blocked.test", true),
            (51_302, "www.fine.test", false),
        ] {
            mock.inject_from_host(craft_ipv4_tcp_syn(
                Ipv4Addr::new(198, 18, 0, 2),
                sport,
                Ipv4Addr::LOCALHOST,
                port,
            ));
            stack.step(&mock, &ctx, &handle);
            let syn_ack = mock.take_to_host().expect("the app must get to speak");
            let ask = format!("GET / HTTP/1.1\r\nHost: {host}\r\n\r\n");
            mock.inject_from_host(first_data(&syn_ack, ask.as_bytes()));
            let mut reset = false;
            let mut dialed = None;
            for _ in 0..200 {
                stack.step(&mock, &ctx, &handle);
                while let Some(pkt) = mock.take_to_host() {
                    reset |= parse_ip_packet(&pkt).unwrap().tcp_flags & 0x04 != 0;
                }
                let wait = Duration::from_millis(5);
                if let Ok(got) = tokio::time::timeout(wait, upstream.accept()).await {
                    dialed = Some(got.unwrap().0);
                }
                if reset || dialed.is_some() {
                    break;
                }
            }
            assert_eq!((reset, dialed.is_none()), (refused, refused), "{host}");
            if let Some(mut sock) = dialed {
                let mut got = vec![0; ask.len()];
                sock.read_exact(&mut got).await.unwrap();
                assert_eq!(got, ask.as_bytes(), "the bytes looked at are forwarded");
            }
            let snap = ctx.telemetry.snapshot(1);
            assert_eq!(snap.recent_connections[0].dst_host, host);
        }
        assert_eq!(ctx.telemetry.snapshot(5).blocked_connections, 1);
    }

    /// With no domain rule nothing waits for the name, yet the list still
    /// shows it: it is read from the bytes as they are relayed.
    #[tokio::test]
    async fn a_connection_is_listed_by_name_without_any_domain_rule() {
        let upstream = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = upstream.local_addr().unwrap().port();
        let ctx = make_ctx(RuleAction::Direct, DnsAndLeakConfig::default());
        let mock = MockTunDevice::new(1500);
        let mut stack = TunStack::new(&TunConfig::default());
        let handle = tokio::runtime::Handle::current();
        mock.inject_from_host(craft_ipv4_tcp_syn(
            Ipv4Addr::new(198, 18, 0, 2),
            51_311,
            Ipv4Addr::LOCALHOST,
            port,
        ));
        stack.step(&mock, &ctx, &handle);
        // Decided and dialed at the SYN, before the app has said anything.
        let (mut sock, _) = upstream.accept().await.unwrap();
        let row = ctx.telemetry.snapshot(1).recent_connections.remove(0);
        assert_eq!(row.dst_host, "127.0.0.1");
        let syn_ack = mock.take_to_host().expect("SYN-ACK");
        let ask = "GET / HTTP/1.1\r\nHost: www.example.test\r\n\r\n";
        mock.inject_from_host(first_data(&syn_ack, ask.as_bytes()));
        let mut got = vec![0; ask.len()];
        let read = sock.read_exact(&mut got);
        tokio::pin!(read);
        for _ in 0..200 {
            stack.step(&mock, &ctx, &handle);
            if tokio::time::timeout(Duration::from_millis(5), &mut read)
                .await
                .is_ok()
            {
                break;
            }
        }
        assert_eq!(got, ask.as_bytes());
        let row = ctx.telemetry.snapshot(1).recent_connections.remove(0);
        assert_eq!(row.dst_host, "www.example.test");
        assert_eq!(row.dst_ip, Some(Ipv4Addr::LOCALHOST.into()));
    }

    #[test]
    fn reset_works_for_ipv6_and_ignores_other_packets() {
        let syn = tests_support::craft_ipv6_tcp_syn(
            "2001:db8::1".parse().unwrap(),
            40_000,
            "2001:db8::2".parse().unwrap(),
            443,
        );
        let reply = build_tcp_reset(&syn).unwrap();
        let ip = Ipv6Packet::new_checked(&reply[..]).unwrap();
        let tcp = TcpPacket::new_checked(ip.payload()).unwrap();
        assert!(tcp.verify_checksum(&ip.src_addr().into(), &ip.dst_addr().into()));
        assert_eq!((tcp.src_port(), tcp.dst_port()), (443, 40_000));
        assert!(tcp.rst() && tcp.ack());
        let udp = build_udp_packet(
            "10.0.0.1:1".parse().unwrap(),
            "10.0.0.2:2".parse().unwrap(),
            b"x",
        );
        assert!(build_tcp_reset(&udp.unwrap()).is_none());
        assert!(build_tcp_reset(&[]).is_none());
    }

    #[tokio::test]
    async fn blocked_rule_resets_the_syn_and_records_tun_telemetry() {
        let cfg = TunConfig::default();
        let mock = MockTunDevice::new(1500);
        let ctx = make_ctx(RuleAction::Block, DnsAndLeakConfig::default());
        let mut stack = TunStack::new(&cfg);

        let syn = craft_ipv4_tcp_syn(
            Ipv4Addr::new(198, 18, 0, 2),
            51235,
            Ipv4Addr::new(203, 0, 113, 10),
            80,
        );
        mock.inject_from_host(syn.clone());
        stack.step(&mock, &ctx, &tokio::runtime::Handle::current());

        assert_reset(&mock.take_to_host().expect("a refused SYN is reset"), &syn);
        assert!(mock.take_to_host().is_none());
        let snap = ctx.telemetry.snapshot(5);
        assert_eq!(snap.blocked_connections, 1);
        assert_eq!(snap.recent_connections[0].engine_used, EngineMode::Tun);
    }

    #[tokio::test]
    async fn udp_packet_relays_to_real_loopback_echo_server_and_returns_valid_packet() {
        let echo = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let echo_addr = echo.local_addr().unwrap();
        let echo_task = tokio::spawn(async move {
            let mut buf = [0u8; 64];
            let (n, peer) = echo.recv_from(&mut buf).await.unwrap();
            echo.send_to(&buf[..n], peer).await.unwrap();
        });

        let cfg = TunConfig::default();
        let mock = MockTunDevice::new(1500);
        let ctx = make_ctx(RuleAction::Direct, DnsAndLeakConfig::default());
        let mut stack = TunStack::new(&cfg);

        let src = SocketAddr::from(([198, 18, 0, 2], 40000));
        let req = build_udp_packet(src, echo_addr, b"tun-udp-ok").unwrap();
        mock.inject_from_host(req);

        let handle = tokio::runtime::Handle::current();
        let mut reply = None;
        for _ in 0..40 {
            stack.step(&mock, &ctx, &handle);
            if let Some(pkt) = mock.take_to_host() {
                reply = Some(pkt);
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        echo_task.await.unwrap();

        let reply_pkt = reply.expect("expected echoed UDP packet from TUN stack");
        let parsed = parse_ip_packet(&reply_pkt).unwrap();
        assert_eq!(parsed.proto, 17);
        assert_eq!(parsed.src, echo_addr);
        assert_eq!(parsed.dst, src);
        assert_eq!(parsed.payload, b"tun-udp-ok");
    }

    #[tokio::test]
    async fn owner_lookup_runs_off_the_stack_thread_and_keeps_early_packets() {
        let cfg = TunConfig::default();
        let mock = MockTunDevice::new(1500);
        let ctx = make_ctx(RuleAction::Block, DnsAndLeakConfig::default());
        let mut stack = TunStack::new(&cfg);
        stack.set_inline_owner_lookup(false);
        let handle = tokio::runtime::Handle::current();

        // A new TCP flow and a new UDP flow wait for their owner without
        // being decided in this step.
        let syn = craft_ipv4_tcp_syn(
            Ipv4Addr::new(198, 18, 0, 2),
            51299,
            Ipv4Addr::new(203, 0, 113, 10),
            80,
        );
        mock.inject_from_host(syn.clone());
        let src = SocketAddr::from(([198, 18, 0, 2], 40099));
        let dst = SocketAddr::from(([203, 0, 113, 10], 53));
        for payload in [b"a", b"b"] {
            mock.inject_from_host(build_udp_packet(src, dst, payload).unwrap());
        }
        // A retransmitted SYN joins the waiting flow instead of opening another.
        // It goes into the same step: answers are only taken at the start of a
        // step, so a fast lookup cannot decide the flow in between.
        mock.inject_from_host(syn.clone());
        stack.step(&mock, &ctx, &handle);
        assert!(stack.has_pending());
        assert_eq!(ctx.telemetry.snapshot(5).total_connections, 0);

        for _ in 0..200 {
            stack.step(&mock, &ctx, &handle);
            if !stack.has_pending() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        assert!(!stack.has_pending(), "lookup answers must arrive");
        let snap = ctx.telemetry.snapshot(5);
        assert_eq!(snap.total_connections, 2, "one decision per flow");
        assert_eq!(snap.blocked_connections, 2);
        assert_reset(&mock.take_to_host().expect("a refused SYN is reset"), &syn);
        assert_unreachable(
            &mock
                .take_to_host()
                .expect("a refused UDP flow gets unreachable"),
        );
        assert!(mock.take_to_host().is_none());

        // Later datagrams of the refused UDP flow are dropped without a new decision.
        mock.inject_from_host(build_udp_packet(src, dst, b"c").unwrap());
        stack.step(&mock, &ctx, &handle);
        assert!(!stack.has_pending());
        assert_unreachable(
            &mock
                .take_to_host()
                .expect("later refused UDP datagram gets unreachable"),
        );
        assert_eq!(ctx.telemetry.snapshot(5).total_connections, 2);
    }

    fn assert_unreachable(reply: &[u8]) {
        assert!(reply.len() >= 28 && reply[0] >> 4 == 4);
        assert_eq!((reply[9], reply[20], reply[21]), (1, 3, 3));
        assert_eq!(internet_checksum(0, &reply[..20]), 0);
        assert_eq!(internet_checksum(0, &reply[20..]), 0);
    }

    #[tokio::test]
    async fn quic_drop_policy_drops_udp_443_in_tun_stack() {
        let cfg = TunConfig::default();
        let mock = MockTunDevice::new(1500);
        let dns = DnsAndLeakConfig {
            quic_policy: QuicFallbackPolicy::DropUdp443ToForceTcp,
            ..Default::default()
        };
        let ctx = make_ctx(RuleAction::Direct, dns);
        let mut stack = TunStack::new(&cfg);

        let pkt = build_udp_packet(
            SocketAddr::from(([198, 18, 0, 2], 40001)),
            SocketAddr::from(([1, 1, 1, 1], 443)),
            b"\xc0\x00\x00\x00\x01quic-init",
        )
        .unwrap();
        mock.inject_from_host(pkt);
        stack.step(&mock, &ctx, &tokio::runtime::Handle::current());
        let snap = ctx.telemetry.snapshot(5);
        assert_eq!(snap.total_connections, 1);
        assert_eq!(snap.blocked_connections, 1);
        assert!(stack.udp_sessions.is_empty());
        assert_eq!(stack.udp_refused.len(), 1);
        assert_unreachable(
            &mock
                .take_to_host()
                .expect("refused QUIC datagram replies with ICMP port unreachable"),
        );

        // Subsequent datagrams on the refused UDP:443 flow reply unreachable without a new flow record.
        let pkt2 = build_udp_packet(
            SocketAddr::from(([198, 18, 0, 2], 40001)),
            SocketAddr::from(([1, 1, 1, 1], 443)),
            b"\xc0\x00\x00\x00\x01quic-retry",
        )
        .unwrap();
        mock.inject_from_host(pkt2);
        stack.step(&mock, &ctx, &tokio::runtime::Handle::current());
        assert_unreachable(&mock.take_to_host().expect("retry also gets unreachable"));
        assert_eq!(ctx.telemetry.snapshot(5).total_connections, 1);
    }

    #[tokio::test]
    async fn udp_proxy_rule_routes_via_socks5_udp_associate_and_never_leaks_direct() {
        let canary = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let canary_addr = canary.local_addr().unwrap();

        let socks_tcp = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let socks_addr = socks_tcp.local_addr().unwrap();
        let socks_udp = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let relay_port = socks_udp.local_addr().unwrap().port();
        let (done_tx, done_rx) = tokio::sync::oneshot::channel::<()>();

        let socks_task = tokio::spawn(async move {
            let (mut ctl, _) = socks_tcp.accept().await.unwrap();
            let mut greet = [0u8; 3];
            ctl.read_exact(&mut greet).await.unwrap();
            assert_eq!(greet, [5, 1, 0]);
            ctl.write_all(&[5, 0]).await.unwrap();

            let mut assoc = [0u8; 10];
            ctl.read_exact(&mut assoc).await.unwrap();
            assert_eq!(&assoc[..4], &[5, 3, 0, 1]);
            // Return unspecified 0.0.0.0 so the client must substitute the SOCKS5 hop IP.
            let mut rep = vec![5, 0, 0, 1, 0, 0, 0, 0];
            rep.extend_from_slice(&relay_port.to_be_bytes());
            ctl.write_all(&rep).await.unwrap();

            let mut buf = [0u8; 2048];
            let (n, peer) = socks_udp.recv_from(&mut buf).await.unwrap();
            let frame = wire::Datagram::parse(&buf[..n]).expect("valid SOCKS5 UDP frame");
            assert_eq!(frame.target.ip(), Some(canary_addr.ip()));
            assert_eq!(frame.target.port, canary_addr.port());
            assert_eq!(frame.payload, b"via-socks5-udp");

            let mut out = wire::header(canary_addr);
            out.extend_from_slice(b"socks5-udp-reply");
            socks_udp.send_to(&out, peer).await.unwrap();
            let _ = done_rx.await;
        });

        let node = proxy_node("socks-udp", ProxyProtocol::Socks5, socks_addr, true);
        let ctx = make_ctx_with(
            vec![node],
            RuleAction::Proxy("socks-udp".into()),
            DnsAndLeakConfig::default(),
            AdvancedProtectionConfig::default(),
        );
        let cfg = TunConfig::default();
        let mock = MockTunDevice::new(1500);
        let mut stack = TunStack::new(&cfg);

        let src = SocketAddr::from(([198, 18, 0, 2], 41000));
        let pkt = build_udp_packet(src, canary_addr, b"via-socks5-udp").unwrap();
        mock.inject_from_host(pkt);

        let handle = tokio::runtime::Handle::current();
        let mut reply = None;
        for _ in 0..80 {
            stack.step(&mock, &ctx, &handle);
            if let Some(p) = mock.take_to_host() {
                reply = Some(p);
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let _ = done_tx.send(());
        socks_task.await.unwrap();

        let reply_pkt = reply.expect("expected UDP reply via SOCKS5 UDP ASSOCIATE");
        let parsed = parse_ip_packet(&reply_pkt).unwrap();
        assert_eq!(parsed.proto, 17);
        assert_eq!(parsed.src, canary_addr);
        assert_eq!(parsed.dst, src);
        assert_eq!(parsed.payload, b"socks5-udp-reply");

        let mut cbuf = [0u8; 64];
        assert!(
            tokio::time::timeout(Duration::from_millis(80), canary.recv(&mut cbuf))
                .await
                .is_err(),
            "proxied UDP traffic must never leak directly to destination"
        );
    }

    #[tokio::test]
    async fn udp_proxy_rule_fails_closed_for_http_non_udp_and_missing_proxy() {
        let canary = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let canary_addr = canary.local_addr().unwrap();
        let dummy = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let dummy_addr = dummy.local_addr().unwrap();

        let cases = [
            (
                vec![proxy_node(
                    "http-up",
                    ProxyProtocol::Http,
                    dummy_addr,
                    false,
                )],
                RuleAction::Proxy("http-up".into()),
                AdvancedProtectionConfig::default(),
            ),
            (
                vec![proxy_node(
                    "socks-no-udp",
                    ProxyProtocol::Socks5,
                    dummy_addr,
                    false,
                )],
                RuleAction::Proxy("socks-no-udp".into()),
                AdvancedProtectionConfig::default(),
            ),
            (
                vec![],
                RuleAction::Proxy("missing-node".into()),
                AdvancedProtectionConfig::default(),
            ),
            (
                vec![proxy_node(
                    "socks-udp",
                    ProxyProtocol::Socks5,
                    dummy_addr,
                    true,
                )],
                RuleAction::Proxy("socks-udp".into()),
                AdvancedProtectionConfig {
                    udp_policy: UdpPolicy::BypassUdp,
                    ..Default::default()
                },
            ),
        ];

        let handle = tokio::runtime::Handle::current();
        for (idx, (proxies, action, protection)) in cases.into_iter().enumerate() {
            let ctx = make_ctx_with(proxies, action, DnsAndLeakConfig::default(), protection);
            let cfg = TunConfig::default();
            let mock = MockTunDevice::new(1500);
            let mut stack = TunStack::new(&cfg);

            let src = SocketAddr::from(([198, 18, 0, 2], 42000 + idx as u16));
            let pkt = build_udp_packet(src, canary_addr, b"must-not-leak").unwrap();
            mock.inject_from_host(pkt);
            stack.step(&mock, &ctx, &handle);
            tokio::task::yield_now().await;

            assert_unreachable(
                &mock
                    .take_to_host()
                    .expect("refused UDP proxy replies with ICMP port unreachable"),
            );
            assert_eq!(
                ctx.telemetry.snapshot(5).blocked_connections,
                1,
                "case {idx} must record blocked connection"
            );
        }

        let mut cbuf = [0u8; 64];
        assert!(
            tokio::time::timeout(Duration::from_millis(80), canary.recv(&mut cbuf))
                .await
                .is_err(),
            "fail-closed UDP proxy cases must never send directly"
        );
    }

    #[tokio::test]
    async fn udp_dns_behind_a_node_without_udp_asks_over_tcp_instead_of_refusing() {
        let upstream = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let ctx = make_ctx_with(
            vec![proxy_node(
                "noudp",
                ProxyProtocol::Socks5,
                upstream.local_addr().unwrap(),
                false,
            )],
            RuleAction::Proxy("noudp".into()),
            DnsAndLeakConfig::default(),
            AdvancedProtectionConfig::default(),
        );
        let mock = MockTunDevice::new(1500);
        let mut stack = TunStack::new(&TunConfig::default());
        let src = SocketAddr::from(([198, 18, 0, 2], 42100));
        let dns = SocketAddr::from(([198, 51, 103, 53], 53));
        let query =
            crate::dns::wire::build_query(7, "site.example", crate::dns::wire::TYPE_A).unwrap();
        mock.inject_from_host(build_udp_packet(src, dns, &query).unwrap());
        for _ in 0..50 {
            stack.step(&mock, &ctx, &tokio::runtime::Handle::current());
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(mock.take_to_host().is_none(), "refused instead of relayed");
        tokio::time::timeout(Duration::from_secs(3), upstream.accept())
            .await
            .expect("the question goes to the node over TCP")
            .unwrap();
    }

    #[tokio::test]
    async fn tcp_backpressure_delivers_all_bytes_and_fin_without_drops() {
        tokio::time::timeout(Duration::from_secs(15), async {
            let server = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let server_addr = server.local_addr().unwrap();
            let release = Arc::new(tokio::sync::Notify::new());
            let srv_release = Arc::clone(&release);
            let server_task = tokio::spawn(async move {
                let (mut stream, _) = server.accept().await.unwrap();
                srv_release.notified().await;
                let mut got = Vec::new();
                stream.read_to_end(&mut got).await.unwrap();
                got
            });

            let total_bytes: usize = 1_200_000;
            let expected: Vec<u8> = (0..total_bytes)
                .map(|i| ((i.wrapping_mul(31).wrapping_add(17)) & 0xFF) as u8)
                .collect();

            let cfg = TunConfig::default();
            let mock = MockTunDevice::new(1500);
            let ctx = make_ctx(RuleAction::Direct, DnsAndLeakConfig::default());
            let mut stack = TunStack::new(&cfg);

            let client_ip = Ipv4Addr::new(198, 18, 0, 2);
            let (mut c_phy, mut c_iface) = new_client_iface(client_ip, cfg.ipv4_addr);
            let mut c_sockets = SocketSet::new(vec![]);
            let mut c_sock = SmolTcpSocket::new(
                SmolTcpBuffer::new(vec![0u8; TCP_BUF_SIZE]),
                SmolTcpBuffer::new(vec![0u8; TCP_BUF_SIZE]),
            );
            c_sock
                .connect(
                    c_iface.context(),
                    IpEndpoint::new(server_addr.ip().into(), server_addr.port()),
                    (IpAddress::Ipv4(client_ip), 54321u16),
                )
                .unwrap();
            let c_handle = c_sockets.add(c_sock);

            let handle = tokio::runtime::Handle::current();
            let started = Instant::now();
            let mut sent = 0usize;
            let mut fin_sent = false;
            let mut released = false;
            let mut paused_ticks = 0usize;

            while !server_task.is_finished() {
                let now = SmolInstant::from_millis(
                    started.elapsed().as_millis().min(i64::MAX as u128) as i64,
                );
                let mut moved = false;

                c_iface.poll(now, &mut c_phy, &mut c_sockets);
                while let Some(pkt) = c_phy.tx_queue.pop_front() {
                    mock.inject_from_host(pkt);
                    moved = true;
                }

                if stack.step(&mock, &ctx, &handle) > 0 {
                    moved = true;
                }

                while let Some(pkt) = mock.take_to_host() {
                    c_phy.rx_queue.push_back(pkt);
                    moved = true;
                }

                c_iface.poll(now, &mut c_phy, &mut c_sockets);
                let sock = c_sockets.get_mut::<SmolTcpSocket>(c_handle);
                if sent < expected.len() && sock.can_send() {
                    let end = (sent + 16_384).min(expected.len());
                    if let Ok(n) = sock.send_slice(&expected[sent..end]) {
                        if n > 0 {
                            sent += n;
                            moved = true;
                        }
                    }
                }
                if sent == expected.len() && !fin_sent {
                    sock.close();
                    fin_sent = true;
                    moved = true;
                }

                if !released && sent > 0 {
                    paused_ticks += 1;
                    let saturated = stack.tcp_sessions.values().any(|b| {
                        b.pending_rx.is_some()
                            || b.to_upstream.as_ref().is_some_and(|tx| tx.capacity() == 0)
                    });
                    if saturated || paused_ticks >= 80 {
                        release.notify_one();
                        released = true;
                    }
                }

                if moved {
                    tokio::task::yield_now().await;
                } else {
                    tokio::time::sleep(Duration::from_millis(1)).await;
                }
            }

            let got = server_task.await.unwrap();
            assert_eq!(got.len(), expected.len(), "no TCP bytes may be dropped");
            assert_eq!(got, expected);
        })
        .await
        .expect("TCP backpressure relay timed out");
    }

    #[tokio::test]
    async fn pump_tcp_bridges_retains_pending_rx_when_upstream_channel_full() {
        let cfg = TunConfig::default();
        let mock = MockTunDevice::new(1500);
        let ctx = make_ctx(RuleAction::Direct, DnsAndLeakConfig::default());
        let mut stack = TunStack::new(&cfg);

        let client_ip = Ipv4Addr::new(198, 18, 0, 2);
        let src = SocketAddr::from((client_ip, 54322));
        let dst = SocketAddr::from(([198, 18, 0, 99], 8443));

        // Pre-install a bridge backed by a 1-slot channel so backpressure is deterministic.
        let mut srv_sock = SmolTcpSocket::new(
            SmolTcpBuffer::new(vec![0u8; TCP_BUF_SIZE]),
            SmolTcpBuffer::new(vec![0u8; TCP_BUF_SIZE]),
        );
        srv_sock
            .listen(IpEndpoint::new(dst.ip().into(), dst.port()))
            .unwrap();
        let srv_handle = stack.sockets.add(srv_sock);
        let (to_up_tx, mut to_up_rx) = mpsc::channel::<Vec<u8>>(1);
        let (_from_up_tx, from_up_rx) = mpsc::channel::<Vec<u8>>(1);
        stack.tcp_sessions.insert(
            (src, dst),
            TcpBridge {
                rx_stalled: Default::default(),
                reset: Default::default(),
                aborted: false,
                handle: srv_handle,
                to_upstream: Some(to_up_tx),
                pending_rx: None,
                from_upstream: from_up_rx,
                pending_tx: AdaptiveStagingBuffer::new(Instant::now()),
                upstream_closed: false,
                created_at: Instant::now(),
                closed_at: None,
            },
        );

        let (mut c_phy, mut c_iface) = new_client_iface(client_ip, cfg.ipv4_addr);
        let mut c_sockets = SocketSet::new(vec![]);
        let mut c_sock = SmolTcpSocket::new(
            SmolTcpBuffer::new(vec![0u8; TCP_BUF_SIZE]),
            SmolTcpBuffer::new(vec![0u8; TCP_BUF_SIZE]),
        );
        c_sock
            .connect(
                c_iface.context(),
                IpEndpoint::new(dst.ip().into(), dst.port()),
                (IpAddress::Ipv4(client_ip), src.port()),
            )
            .unwrap();
        let c_handle = c_sockets.add(c_sock);

        let expected: Vec<u8> = (0..200_000usize).map(|i| (i % 251) as u8).collect();
        let handle = tokio::runtime::Handle::current();
        let started = Instant::now();
        let mut sent = 0usize;

        // Phase 1: push while upstream receiver is paused; channel fills without dropping data.
        for _ in 0..80 {
            let now = SmolInstant::from_millis(
                started.elapsed().as_millis().min(i64::MAX as u128) as i64
            );
            c_iface.poll(now, &mut c_phy, &mut c_sockets);
            while let Some(pkt) = c_phy.tx_queue.pop_front() {
                mock.inject_from_host(pkt);
            }
            stack.step(&mock, &ctx, &handle);
            while let Some(pkt) = mock.take_to_host() {
                c_phy.rx_queue.push_back(pkt);
            }
            c_iface.poll(now, &mut c_phy, &mut c_sockets);
            let sock = c_sockets.get_mut::<SmolTcpSocket>(c_handle);
            if sent < expected.len() && sock.can_send() {
                let end = (sent + 16_384).min(expected.len());
                if let Ok(n) = sock.send_slice(&expected[sent..end]) {
                    sent += n;
                }
            }
        }
        assert_eq!(
            stack
                .tcp_sessions
                .get(&(src, dst))
                .and_then(|b| b.to_upstream.as_ref())
                .map(mpsc::Sender::capacity),
            Some(0),
            "1-slot upstream channel must be saturated"
        );
        assert!(
            sent < expected.len(),
            "TCP receive window backpressure must throttle client while upstream is paused"
        );

        // Phase 2: drain receiver and finish sending + FIN; verify 100% byte fidelity + EOF.
        let mut got = Vec::with_capacity(expected.len());
        let mut fin_sent = false;
        let mut upstream_eof = false;
        for _ in 0..2_000 {
            while let Ok(chunk) = to_up_rx.try_recv() {
                got.extend_from_slice(&chunk);
            }
            let now = SmolInstant::from_millis(
                started.elapsed().as_millis().min(i64::MAX as u128) as i64
            );
            c_iface.poll(now, &mut c_phy, &mut c_sockets);
            while let Some(pkt) = c_phy.tx_queue.pop_front() {
                mock.inject_from_host(pkt);
            }
            stack.step(&mock, &ctx, &handle);
            while let Some(pkt) = mock.take_to_host() {
                c_phy.rx_queue.push_back(pkt);
            }
            c_iface.poll(now, &mut c_phy, &mut c_sockets);
            let sock = c_sockets.get_mut::<SmolTcpSocket>(c_handle);
            if sent < expected.len() && sock.can_send() {
                let end = (sent + 16_384).min(expected.len());
                if let Ok(n) = sock.send_slice(&expected[sent..end]) {
                    sent += n;
                }
            }
            if sent == expected.len() && !fin_sent {
                sock.close();
                fin_sent = true;
            }
            if fin_sent && got.len() == expected.len() {
                match to_up_rx.try_recv() {
                    Err(mpsc::error::TryRecvError::Disconnected) => {
                        upstream_eof = true;
                        break;
                    }
                    Ok(chunk) => got.extend_from_slice(&chunk),
                    Err(mpsc::error::TryRecvError::Empty) => {}
                }
            }
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        assert!(upstream_eof, "client FIN must close to_upstream sender");
        assert_eq!(got, expected);
    }

    #[test]
    fn guard_policy_and_socks5_relay_host_validation() {
        assert!(upstream::should_apply_guard(OutboundGuard::None, false));
        assert!(!upstream::should_apply_guard(OutboundGuard::None, true));
        assert!(upstream::should_apply_guard(
            OutboundGuard::FwMark(0x1898),
            true
        ));
        assert!(!upstream::should_apply_guard(
            OutboundGuard::BoundInterface(4),
            true
        ));
        assert!(upstream::should_apply_guard(
            OutboundGuard::BoundInterface(4),
            false
        ));
        let win = OutboundGuard::WindowsUnicastIf { v4: 4, v6: Some(7) };
        assert!(upstream::should_apply_guard(win, false));
        assert!(!upstream::should_apply_guard(win, true));

        let hop_v4 = IpAddr::V4(Ipv4Addr::LOCALHOST);
        assert_eq!(
            upstream::validate_socks5_relay_host("127.0.0.1", "127.0.0.1", hop_v4).unwrap(),
            hop_v4
        );
        assert_eq!(
            upstream::validate_socks5_relay_host("0.0.0.0", "127.0.0.1", hop_v4).unwrap(),
            hop_v4
        );
        assert_eq!(
            upstream::validate_socks5_relay_host("::", "127.0.0.1", hop_v4).unwrap(),
            hop_v4
        );
        assert_eq!(
            upstream::validate_socks5_relay_host("proxy.local", "proxy.local", hop_v4).unwrap(),
            hop_v4
        );
        assert!(upstream::validate_socks5_relay_host("198.51.100.9", "127.0.0.1", hop_v4).is_err());

        let bypass = AdvancedProtectionConfig {
            udp_policy: UdpPolicy::BypassUdp,
            ..Default::default()
        };
        let proxy_only = AdvancedProtectionConfig {
            udp_policy: UdpPolicy::ProxyUdpViaSocks5,
            ..Default::default()
        };
        let dns = DnsAndLeakConfig::default();
        assert!(udp_policy_rejects(&bypass, &dns, 53, true));
        assert!(!udp_policy_rejects(&bypass, &dns, 53, false));
        assert!(udp_policy_rejects(&proxy_only, &dns, 53, false));
        assert!(!udp_policy_rejects(&proxy_only, &dns, 53, true));

        let follow = AdvancedProtectionConfig::default();
        let drop_quic = DnsAndLeakConfig {
            quic_policy: QuicFallbackPolicy::DropUdp443ToForceTcp,
            ..Default::default()
        };
        assert_eq!(udp_policy_block_reason(&follow, &dns, 443, false), None);
        assert_eq!(udp_policy_block_reason(&follow, &dns, 443, true), None);
        assert_eq!(
            udp_policy_block_reason(&follow, &drop_quic, 443, false),
            Some("quic_policy=DropUdp443ToForceTcp")
        );
        assert_eq!(
            udp_policy_block_reason(&follow, &drop_quic, 443, true),
            Some("quic_policy=DropUdp443ToForceTcp")
        );
        assert_eq!(udp_policy_block_reason(&follow, &drop_quic, 53, true), None);
        let block_all = AdvancedProtectionConfig {
            udp_policy: UdpPolicy::BlockAllUdpOnRuleMatch,
            ..Default::default()
        };
        assert_eq!(
            udp_policy_block_reason(&block_all, &dns, 53, false),
            Some("udp_policy=BlockAllUdpOnRuleMatch")
        );

        let loop_ctx = make_ctx(RuleAction::Direct, DnsAndLeakConfig::default());
        assert!(upstream::ensure_no_upstream_loop(
            &loop_ctx,
            SocketAddr::from(([127, 0, 0, 1], 1080)),
            SocketAddr::from(([127, 0, 0, 1], 1080)),
        )
        .is_err());
        assert!(upstream::ensure_no_upstream_loop(
            &loop_ctx,
            SocketAddr::from(([127, 0, 0, 1], 1080)),
            SocketAddr::from((Ipv6Addr::LOCALHOST, 1080)),
        )
        .is_err());
        assert!(upstream::ensure_no_upstream_loop(
            &loop_ctx,
            SocketAddr::from(([127, 0, 0, 1], 8080)),
            SocketAddr::from(([127, 0, 0, 1], 1080)),
        )
        .is_ok());
    }

    #[tokio::test]
    async fn dead_udp_sessions_are_reaped_immediately_on_next_step() {
        let cfg = TunConfig::default();
        let mock = MockTunDevice::new(1500);
        let ctx = make_ctx(RuleAction::Direct, DnsAndLeakConfig::default());
        let mut stack = TunStack::new(&cfg);

        let dead_key = (
            SocketAddr::from(([198, 18, 0, 2], 42001)),
            SocketAddr::from(([1, 1, 1, 1], 53)),
        );
        let live_key = (
            SocketAddr::from(([198, 18, 0, 2], 42002)),
            SocketAddr::from(([8, 8, 8, 8], 53)),
        );

        let (dead_tx, dead_rx) = mpsc::channel::<Vec<u8>>(4);
        drop(dead_rx);
        let (live_tx, _live_rx) = mpsc::channel::<Vec<u8>>(4);

        let snap = ctx.rules.snapshot();
        let prot = ctx.protection.load_full();
        let dns = ctx.dns_cfg.load_full();
        let dead_fp = eim::compute_udp_fingerprint(
            &ctx,
            &snap,
            &prot,
            &dns,
            (0, "", ""),
            None,
            None,
            dead_key.1,
            Some(false),
        );
        let live_fp = eim::compute_udp_fingerprint(
            &ctx,
            &snap,
            &prot,
            &dns,
            (0, "", ""),
            None,
            None,
            live_key.1,
            Some(false),
        );

        stack.udp_sessions.insert(
            dead_key,
            UdpSessionEntry {
                channel: UdpSessionChannel::Dedicated(dead_tx),
                owner: (0, String::new(), String::new()),
                domain: None,
                announced: None,
                fingerprint: dead_fp,
                effective_mtu: 1500,
                is_dns_hijack: false,
                is_quic: false,
                last_active: Instant::now(),
                idle_timeout: Duration::from_secs(3600),
            },
        );
        stack.udp_sessions.insert(
            live_key,
            UdpSessionEntry {
                channel: UdpSessionChannel::Dedicated(live_tx),
                owner: (0, String::new(), String::new()),
                domain: None,
                announced: None,
                fingerprint: live_fp,
                effective_mtu: 1500,
                is_dns_hijack: false,
                is_quic: false,
                last_active: Instant::now(),
                idle_timeout: Duration::from_secs(3600),
            },
        );

        stack.step(&mock, &ctx, &tokio::runtime::Handle::current());
        assert!(
            !stack.udp_sessions.contains_key(&dead_key),
            "exited UDP session must be reaped immediately without waiting for idle_timeout"
        );
        assert!(
            stack.udp_sessions.contains_key(&live_key),
            "active UDP session must remain tracked"
        );
    }

    #[tokio::test]
    async fn simultaneous_close_drains_pending_rx_and_rx_buffer_before_reap() {
        let cfg = TunConfig::default();
        let mock = MockTunDevice::new(1500);
        let ctx = make_ctx(RuleAction::Direct, DnsAndLeakConfig::default());
        let mut stack = TunStack::new(&cfg);

        let client_ip = Ipv4Addr::new(198, 18, 0, 2);
        let src = SocketAddr::from((client_ip, 54323));
        let dst = SocketAddr::from(([198, 18, 0, 99], 8444));

        let mut srv_sock = SmolTcpSocket::new(
            SmolTcpBuffer::new(vec![0u8; TCP_BUF_SIZE]),
            SmolTcpBuffer::new(vec![0u8; TCP_BUF_SIZE]),
        );
        srv_sock
            .listen(IpEndpoint::new(dst.ip().into(), dst.port()))
            .unwrap();
        let srv_handle = stack.sockets.add(srv_sock);

        let chunk0 = b"chunk-0-in-channel-".to_vec();
        let chunk1 = b"chunk-1-in-pending-rx-".to_vec();
        let chunk2: Vec<u8> = (0..24_576usize).map(|i| (i % 251) as u8).collect();
        let mut expected = Vec::with_capacity(chunk0.len() + chunk1.len() + chunk2.len());
        expected.extend_from_slice(&chunk0);
        expected.extend_from_slice(&chunk1);
        expected.extend_from_slice(&chunk2);

        let (to_up_tx, mut to_up_rx) = mpsc::channel::<Vec<u8>>(1);
        to_up_tx.try_send(chunk0).unwrap();
        let (from_up_tx, from_up_rx) = mpsc::channel::<Vec<u8>>(1);
        let mut from_up_tx = Some(from_up_tx);

        stack.tcp_sessions.insert(
            (src, dst),
            TcpBridge {
                rx_stalled: Default::default(),
                reset: Default::default(),
                aborted: false,
                handle: srv_handle,
                to_upstream: Some(to_up_tx),
                pending_rx: Some(chunk1),
                from_upstream: from_up_rx,
                pending_tx: AdaptiveStagingBuffer::new(Instant::now()),
                upstream_closed: false,
                created_at: Instant::now(),
                closed_at: None,
            },
        );

        let (mut c_phy, mut c_iface) = new_client_iface(client_ip, cfg.ipv4_addr);
        let mut c_sockets = SocketSet::new(vec![]);
        let mut c_sock = SmolTcpSocket::new(
            SmolTcpBuffer::new(vec![0u8; TCP_BUF_SIZE]),
            SmolTcpBuffer::new(vec![0u8; TCP_BUF_SIZE]),
        );
        c_sock
            .connect(
                c_iface.context(),
                IpEndpoint::new(dst.ip().into(), dst.port()),
                (IpAddress::Ipv4(client_ip), src.port()),
            )
            .unwrap();
        let c_handle = c_sockets.add(c_sock);

        let handle = tokio::runtime::Handle::current();
        let started = Instant::now();
        let mut sent = 0usize;
        let mut fin_sent = false;
        let mut inactive = false;

        // Phase 1: send all bytes + simultaneous client/server FIN while to_upstream is full.
        for _ in 0..400 {
            let mut moved = false;
            let now = SmolInstant::from_millis(
                started.elapsed().as_millis().min(i64::MAX as u128) as i64
            );
            c_iface.poll(now, &mut c_phy, &mut c_sockets);
            while let Some(pkt) = c_phy.tx_queue.pop_front() {
                mock.inject_from_host(pkt);
                moved = true;
            }
            if stack.step(&mock, &ctx, &handle) > 0 {
                moved = true;
            }
            while let Some(pkt) = mock.take_to_host() {
                c_phy.rx_queue.push_back(pkt);
                moved = true;
            }
            c_iface.poll(now, &mut c_phy, &mut c_sockets);

            let sock = c_sockets.get_mut::<SmolTcpSocket>(c_handle);
            if sent < chunk2.len() && sock.can_send() {
                if let Ok(n) = sock.send_slice(&chunk2[sent..]) {
                    if n > 0 {
                        sent += n;
                        moved = true;
                    }
                }
            }
            if sent == chunk2.len() && !fin_sent {
                sock.close();
                from_up_tx.take();
                fin_sent = true;
                moved = true;
            }

            assert!(
                stack.tcp_sessions.contains_key(&(src, dst)),
                "session must not be reaped while pending_rx or smoltcp RX buffer still needs draining"
            );
            let srv = stack.sockets.get::<SmolTcpSocket>(srv_handle);
            if fin_sent && !srv.is_active() {
                inactive = true;
                break;
            }
            if !moved {
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
        }
        assert!(
            inactive,
            "simultaneous close must reach an inactive TCP state while RX data is queued"
        );
        let bridge = stack
            .tcp_sessions
            .get(&(src, dst))
            .expect("session must stay alive until buffered RX drains");
        assert!(bridge.upstream_closed);
        assert!(bridge.pending_rx.is_some());
        assert!(stack.sockets.get::<SmolTcpSocket>(srv_handle).can_recv());

        // Phase 2: drain upstream receiver and verify byte-exact delivery followed by clean reap.
        let mut got = Vec::with_capacity(expected.len());
        let mut upstream_eof = false;
        for _ in 0..200 {
            loop {
                match to_up_rx.try_recv() {
                    Ok(chunk) => got.extend_from_slice(&chunk),
                    Err(mpsc::error::TryRecvError::Empty) => break,
                    Err(mpsc::error::TryRecvError::Disconnected) => {
                        upstream_eof = true;
                        break;
                    }
                }
            }
            if upstream_eof {
                break;
            }
            stack.step(&mock, &ctx, &handle);
        }
        assert!(upstream_eof, "to_upstream must close after RX drains");
        assert_eq!(got, expected);
        assert!(
            !stack.tcp_sessions.contains_key(&(src, dst)),
            "session must be reaped once buffered RX and pending_rx finish draining"
        );
    }

    #[tokio::test]
    async fn closed_full_upstream_channel_reaps_without_stalling() {
        let cfg = TunConfig::default();
        let mock = MockTunDevice::new(1500);
        let ctx = make_ctx(RuleAction::Direct, DnsAndLeakConfig::default());
        let mut stack = TunStack::new(&cfg);

        let src = SocketAddr::from(([198, 18, 0, 2], 54324));
        let dst = SocketAddr::from(([198, 18, 0, 99], 8445));
        let mut srv_sock = SmolTcpSocket::new(
            SmolTcpBuffer::new(vec![0u8; TCP_BUF_SIZE]),
            SmolTcpBuffer::new(vec![0u8; TCP_BUF_SIZE]),
        );
        srv_sock
            .listen(IpEndpoint::new(dst.ip().into(), dst.port()))
            .unwrap();
        let srv_handle = stack.sockets.add(srv_sock);

        let (to_up_tx, mut to_up_rx) = mpsc::channel::<Vec<u8>>(1);
        to_up_tx.try_send(b"full".to_vec()).unwrap();
        // Close receiver without draining so tx.capacity() == 0 && tx.is_closed().
        to_up_rx.close();
        assert_eq!(to_up_tx.capacity(), 0);
        assert!(to_up_tx.is_closed());
        let (_from_up_tx, from_up_rx) = mpsc::channel::<Vec<u8>>(1);

        stack.tcp_sessions.insert(
            (src, dst),
            TcpBridge {
                rx_stalled: Default::default(),
                reset: Default::default(),
                aborted: false,
                handle: srv_handle,
                to_upstream: Some(to_up_tx),
                pending_rx: None,
                from_upstream: from_up_rx,
                pending_tx: AdaptiveStagingBuffer::new(Instant::now()),
                upstream_closed: false,
                created_at: Instant::now(),
                closed_at: None,
            },
        );

        stack.step(&mock, &ctx, &tokio::runtime::Handle::current());
        assert!(
            !stack.tcp_sessions.contains_key(&(src, dst)),
            "bridge whose full to_upstream channel closed must not stall reaping"
        );
        drop(to_up_rx);
    }

    #[tokio::test]
    async fn run_tcp_exits_promptly_when_bridge_drops_against_silent_peer() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let peer_addr = listener.local_addr().unwrap();
        let (accepted_tx, accepted_rx) = tokio::sync::oneshot::channel::<()>();
        let (hold_tx, hold_rx) = tokio::sync::oneshot::channel::<()>();
        let peer_task = tokio::spawn(async move {
            let (_sock, _) = listener.accept().await.unwrap();
            let _ = accepted_tx.send(());
            let _ = hold_rx.await;
        });

        let ctx = make_ctx(RuleAction::Direct, DnsAndLeakConfig::default());
        let src = SocketAddr::from(([198, 18, 0, 2], 54325));
        let dns = ctx.dns_cfg.load_full();
        let snapshot = ctx.rules.snapshot();
        let outcome = evaluate_flow(
            &dns,
            &snapshot,
            &ctx.loop_guard,
            (0, "", ""),
            peer_addr,
            TransportProtocol::Tcp,
        );
        let record = build_record(
            0,
            "",
            "",
            TransportProtocol::Tcp,
            src,
            peer_addr,
            &outcome,
            None,
        );
        let flow = ctx
            .telemetry
            .begin_flow(record, outcome.eval_ns, &outcome.action, true);
        let (to_up_tx, to_up_rx) = mpsc::channel::<Vec<u8>>(4);
        let (from_up_tx, from_up_rx) = mpsc::channel::<Vec<u8>>(4);

        let req = UpstreamTarget {
            forwarded: None,
            ctx: Arc::clone(&ctx),
            dst: peer_addr,
            domain: None,
            named: false,
            pid: 0,
            process_name: String::new(),
            process_path: String::new(),
            action: RuleAction::Direct,
            node: None,
            nic: None,
            nic_missing_policy: Default::default(),
            guard: OutboundGuard::None,
            flow,
        };
        let run_task = tokio::spawn(async move {
            let reset = AtomicBool::new(false);
            let rx_stalled = AtomicBool::new(false);
            let wake: Waker = Arc::new(|| {});
            upstream::run_tcp(
                req,
                Vec::new(),
                to_up_rx,
                from_up_tx,
                &reset,
                &wake,
                &rx_stalled,
            )
            .await;
        });

        tokio::time::timeout(Duration::from_secs(2), accepted_rx)
            .await
            .expect("peer accept timed out")
            .unwrap();
        // Drop both bridge handles while the remote peer stays completely silent.
        drop(to_up_tx);
        drop(from_up_rx);

        tokio::time::timeout(Duration::from_secs(2), run_task)
            .await
            .expect("run_tcp must exit promptly instead of leaking against a silent peer")
            .unwrap();
        let snap = ctx.telemetry.snapshot(5);
        assert_eq!(snap.active_connections, 0);
        assert_eq!(snap.closed_connections, 1);

        let _ = hold_tx.send(());
        peer_task.await.unwrap();
    }

    #[test]
    fn is_valid_tcp_syn_rejects_malformed_flags_and_bad_checksums() {
        // Minimal valid IPv4 TCP SYN (40 bytes)
        let mut pkt = vec![0u8; 40];
        pkt[0] = 0x45;
        pkt[2..4].copy_from_slice(&40u16.to_be_bytes());
        pkt[8] = 64;
        pkt[9] = 6;
        pkt[12..16].copy_from_slice(&[10, 0, 0, 2]);
        pkt[16..20].copy_from_slice(&[1, 1, 1, 1]);
        pkt[20..22].copy_from_slice(&50000u16.to_be_bytes());
        pkt[22..24].copy_from_slice(&443u16.to_be_bytes());
        pkt[32] = 0x50;
        pkt[33] = 0x02; // SYN
        assert!(crate::windivert_engine::nat::recalc_checksums(&mut pkt));
        assert!(is_valid_tcp_syn(0x02, &pkt));

        // Corrupt TCP checksum must be rejected.
        let mut bad_csum = pkt.clone();
        bad_csum[36] ^= 0xFF;
        assert!(!is_valid_tcp_syn(0x02, &bad_csum));

        // SYN|RST and SYN|FIN must be rejected even with valid checksums.
        for bad_flags in [0x02 | 0x04, 0x02 | 0x01, 0x02 | 0x10] {
            let mut f = pkt.clone();
            f[33] = bad_flags;
            assert!(crate::windivert_engine::nat::recalc_checksums(&mut f));
            assert!(!is_valid_tcp_syn(bad_flags, &f));
        }
    }

    #[tokio::test]
    async fn guest_rst_under_bidirectional_backpressure_reaps_bridge_and_unblocks_upstream() {
        let cfg = TunConfig::default();
        let mock = MockTunDevice::new(1500);
        let ctx = make_ctx(RuleAction::Direct, DnsAndLeakConfig::default());
        let mut stack = TunStack::new(&cfg);

        let client_ip = Ipv4Addr::new(198, 18, 0, 2);
        let src = SocketAddr::from((client_ip, 54399));
        let dst = SocketAddr::from(([198, 18, 0, 99], 8443));

        // Pre-install a bridge whose smoltcp socket aborted/closed (as after guest RST)
        // while pending_rx is still occupied because to_upstream is full.
        let mut srv_sock = SmolTcpSocket::new(
            SmolTcpBuffer::new(vec![0u8; 4096]),
            SmolTcpBuffer::new(vec![0u8; 4096]),
        );
        // Fresh SmolTcpSocket starts in TcpState::Closed (identical to post-RST state).
        assert_eq!(srv_sock.state(), TcpState::Closed);
        srv_sock.abort();
        let srv_handle = stack.sockets.add(srv_sock);

        let (to_up_tx, mut to_up_rx) = mpsc::channel::<Vec<u8>>(1);
        to_up_tx.try_send(vec![1; 16]).unwrap(); // to_upstream is full
        let (from_up_tx, from_up_rx) = mpsc::channel::<Vec<u8>>(1);
        from_up_tx.try_send(vec![2; 16]).unwrap(); // from_upstream is also full

        let mut pending_tx = AdaptiveStagingBuffer::new(Instant::now());
        pending_tx.push(
            &vec![3; stack.buffer_cfg.max_bytes],
            &stack.buffer_cfg,
            Instant::now(),
        );

        stack.tcp_sessions.insert(
            (src, dst),
            TcpBridge {
                handle: srv_handle,
                to_upstream: Some(to_up_tx),
                pending_rx: Some(vec![4; 16]),
                from_upstream: from_up_rx,
                pending_tx,
                upstream_closed: false,
                rx_stalled: Default::default(),
                reset: Default::default(),
                aborted: false,
                created_at: Instant::now(),
                closed_at: None,
            },
        );

        stack.step(&mock, &ctx, &tokio::runtime::Handle::current());

        assert!(
            stack.tcp_sessions.is_empty(),
            "aborted/closed guest socket must not stay orphaned behind pending_rx"
        );
        assert!(
            from_up_tx.is_closed(),
            "from_upstream must close so blocked downstream relays exit immediately"
        );
        // Upstream receiver also observes clean channel closure once its 1 queued item is read.
        let _ = to_up_rx.recv().await;
        assert!(to_up_rx.recv().await.is_none());
    }

    #[test]
    fn socks5_cloud_nat_private_bnd_addr_falls_back_to_public_hop() {
        let public_hop = IpAddr::V4(Ipv4Addr::new(8, 138, 85, 130));
        // Cloud 1:1 NAT / container private BND.ADDR falls back safely to public hop.
        assert_eq!(
            upstream::validate_socks5_relay_host("172.18.0.5", "proxy.cloud.example", public_hop)
                .unwrap(),
            public_hop
        );
        assert_eq!(
            upstream::validate_socks5_relay_host("10.0.0.4", "8.138.85.130", public_hop).unwrap(),
            public_hop
        );
        // Cross-public-host third-party redirect must still be rejected.
        assert!(
            upstream::validate_socks5_relay_host("1.2.3.4", "8.138.85.130", public_hop).is_err()
        );
        assert!(upstream::validate_socks5_relay_host(
            "198.51.100.9",
            "127.0.0.1",
            IpAddr::V4(Ipv4Addr::LOCALHOST)
        )
        .is_err());
    }

    #[tokio::test]
    async fn full_cone_eim_reuses_single_udp_associate_and_eif_delivers_third_party_while_enforcing_block_rules(
    ) {
        let socks_tcp = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let socks_addr = socks_tcp.local_addr().unwrap();
        let socks_udp = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let relay_port = socks_udp.local_addr().unwrap().port();

        let assoc_count = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let assoc_count_srv = Arc::clone(&assoc_count);
        let client_udp_ports = Arc::new(parking_lot::Mutex::new(Vec::<u16>::new()));
        let ports_srv = Arc::clone(&client_udp_ports);
        let targets_seen = Arc::new(parking_lot::Mutex::new(Vec::<SocketAddr>::new()));
        let targets_srv = Arc::clone(&targets_seen);
        let (done_tx, mut done_rx) = tokio::sync::oneshot::channel::<()>();

        let third_party: SocketAddr = "203.0.113.99:44444".parse().unwrap();
        let blocked_dst: SocketAddr = "192.0.2.99:9999".parse().unwrap();

        let socks_task = tokio::spawn(async move {
            let mut controls = Vec::new();
            let mut buf = [0u8; 2048];
            let mut injected_eif = false;
            loop {
                tokio::select! {
                    _ = &mut done_rx => break,
                    Ok((mut ctl, _)) = socks_tcp.accept() => {
                        let mut greet = [0u8; 3];
                        if ctl.read_exact(&mut greet).await.is_err() {
                            continue;
                        }
                        let _ = ctl.write_all(&[5, 0]).await;
                        let mut assoc = [0u8; 10];
                        if ctl.read_exact(&mut assoc).await.is_err() {
                            continue;
                        }
                        // Verify RFC 1928 wildcard 0.0.0.0:0.
                        assert_eq!(assoc, [5, 3, 0, 1, 0, 0, 0, 0, 0, 0]);
                        assoc_count_srv.fetch_add(1, Ordering::SeqCst);
                        let mut rep = vec![5, 0, 0, 1, 127, 0, 0, 1];
                        rep.extend_from_slice(&relay_port.to_be_bytes());
                        let _ = ctl.write_all(&rep).await;
                        controls.push(ctl);
                    }
                    Ok((n, peer)) = socks_udp.recv_from(&mut buf) => {
                        let frame = wire::Datagram::parse(&buf[..n]).expect("valid SOCKS5 UDP frame");
                        let dst = SocketAddr::new(frame.target.ip().unwrap(), frame.target.port);
                        ports_srv.lock().push(peer.port());
                        targets_srv.lock().push(dst);
                        let mut reply = wire::header(dst);
                        reply.extend_from_slice(b"echo:");
                        reply.extend_from_slice(frame.payload);
                        let _ = socks_udp.send_to(&reply, peer).await;

                        // After seeing 2 distinct targets, inject unsolicited EIF packets:
                        // 1) from a blocked peer (must be dropped by EIF policy check)
                        // 2) from an allowed 3rd external peer (must reach local app!)
                        if !injected_eif && targets_srv.lock().len() >= 2 {
                            injected_eif = true;
                            let mut blocked_eif = wire::header(blocked_dst);
                            blocked_eif.extend_from_slice(b"must-drop-blocked-eif");
                            let _ = socks_udp.send_to(&blocked_eif, peer).await;

                            let mut allowed_eif = wire::header(third_party);
                            allowed_eif.extend_from_slice(b"hello-from-third-party-eif");
                            let _ = socks_udp.send_to(&allowed_eif, peer).await;
                        }
                    }
                }
            }
        });

        let node = proxy_node("socks-eim", ProxyProtocol::Socks5, socks_addr, true);
        let block_rule = proxyfilter_core::RoutingRule {
            id: "block-peer".into(),
            name: "Block 192.0.2.99".into(),
            enabled: true,
            priority: 100,
            cidrs: vec!["192.0.2.99/32".into()],
            action: RuleAction::Block,
            ..Default::default()
        };
        let ctx = make_ctx_with(
            vec![node.clone()],
            RuleAction::Proxy("socks-eim".into()),
            DnsAndLeakConfig::default(),
            AdvancedProtectionConfig::default(),
        );
        ctx.rules.hot_reload(
            vec![block_rule],
            vec![node],
            RuleAction::Proxy("socks-eim".into()),
        );

        let mock = MockTunDevice::new(1500);
        let mut stack = TunStack::new(&TunConfig::default());
        let handle = tokio::runtime::Handle::current();

        let src = SocketAddr::from(([198, 18, 0, 2], 7551));
        let dst1 = SocketAddr::from(([203, 0, 113, 10], 19132));
        let dst2 = SocketAddr::from(([198, 51, 100, 20], 19132));

        mock.inject_from_host(build_udp_packet(src, dst1, b"pkt1").unwrap());
        mock.inject_from_host(build_udp_packet(src, dst2, b"pkt2").unwrap());
        mock.inject_from_host(build_udp_packet(src, blocked_dst, b"blocked-out").unwrap());

        let mut received = Vec::<(SocketAddr, Vec<u8>)>::new();
        let mut got_icmp_unreachable = false;
        for _ in 0..120 {
            stack.step(&mock, &ctx, &handle);
            while let Some(pkt) = mock.take_to_host() {
                if pkt.len() >= 28
                    && (pkt[0] >> 4) == 4
                    && pkt[9] == 1
                    && pkt[20] == 3
                    && pkt[21] == 3
                {
                    got_icmp_unreachable = true;
                } else if let Some(parsed) = parse_ip_packet(&pkt) {
                    if parsed.proto == 17 && parsed.dst == src {
                        received.push((parsed.src, parsed.payload.to_vec()));
                    }
                }
            }
            if received.iter().any(|(from, _)| *from == third_party)
                && received.iter().any(|(from, _)| *from == dst1)
                && received.iter().any(|(from, _)| *from == dst2)
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let _ = done_tx.send(());
        socks_task.await.unwrap();

        assert_eq!(
            assoc_count.load(Ordering::SeqCst),
            1,
            "EIM must reuse a single SOCKS5 UDP ASSOCIATE for both targets from the same local port"
        );
        let ports = client_udp_ports.lock().clone();
        assert_eq!(ports.len(), 2);
        assert_eq!(
            ports[0], ports[1],
            "both targets must leave from the same mapped UDP port (EIM)"
        );
        let seen = targets_seen.lock().clone();
        assert!(
            !seen.contains(&blocked_dst),
            "blocked target must never be sent into the EIM transport"
        );
        assert!(
            got_icmp_unreachable,
            "blocked outbound UDP gets ICMP unreachable"
        );
        assert!(received.contains(&(dst1, b"echo:pkt1".to_vec())));
        assert!(received.contains(&(dst2, b"echo:pkt2".to_vec())));
        assert!(
            received.contains(&(third_party, b"hello-from-third-party-eif".to_vec())),
            "EIF must deliver allowed third-party peer datagrams to the local app"
        );
        assert!(
            !received.iter().any(|(from, _)| *from == blocked_dst),
            "EIF must drop inbound datagrams from peers matching a Block rule"
        );
    }

    #[tokio::test]
    async fn policy_hot_reload_keeps_unrelated_udp_associate_alive_and_evicts_blocked_flow() {
        let socks_tcp = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let socks_addr = socks_tcp.local_addr().unwrap();
        let socks_udp = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let relay_port = socks_udp.local_addr().unwrap().port();

        let assoc_count = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let assoc_srv = Arc::clone(&assoc_count);
        let udp_rx_count = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let udp_rx_srv = Arc::clone(&udp_rx_count);
        let (done_tx, mut done_rx) = tokio::sync::oneshot::channel::<()>();

        let socks_task = tokio::spawn(async move {
            let mut controls = Vec::new();
            let mut buf = [0u8; 2048];
            loop {
                tokio::select! {
                    _ = &mut done_rx => break,
                    Ok((mut ctl, _)) = socks_tcp.accept() => {
                        let mut greet = [0u8; 3];
                        if ctl.read_exact(&mut greet).await.is_err() {
                            continue;
                        }
                        let _ = ctl.write_all(&[5, 0]).await;
                        let mut assoc = [0u8; 10];
                        if ctl.read_exact(&mut assoc).await.is_err() {
                            continue;
                        }
                        assoc_srv.fetch_add(1, Ordering::SeqCst);
                        let mut rep = vec![5, 0, 0, 1, 127, 0, 0, 1];
                        rep.extend_from_slice(&relay_port.to_be_bytes());
                        let _ = ctl.write_all(&rep).await;
                        controls.push(ctl);
                    }
                    Ok((n, peer)) = socks_udp.recv_from(&mut buf) => {
                        udp_rx_srv.fetch_add(1, Ordering::SeqCst);
                        let _ = socks_udp.send_to(&buf[..n], peer).await;
                    }
                }
            }
        });

        let main_node = proxy_node("main-socks", ProxyProtocol::Socks5, socks_addr, true);
        let other_node = proxy_node(
            "other-socks",
            ProxyProtocol::Socks5,
            SocketAddr::from(([127, 0, 0, 1], 19999)),
            true,
        );
        let ctx = make_ctx_with(
            vec![main_node.clone(), other_node.clone()],
            RuleAction::Proxy("main-socks".into()),
            DnsAndLeakConfig::default(),
            AdvancedProtectionConfig::default(),
        );
        let mock = MockTunDevice::new(1500);
        let mut stack = TunStack::new(&TunConfig::default());
        let handle = tokio::runtime::Handle::current();

        let src = SocketAddr::from(([198, 18, 0, 2], 7552));
        let dst = SocketAddr::from(([203, 0, 113, 42], 19132));

        // 1. Establish initial UDP ASSOCIATE.
        mock.inject_from_host(build_udp_packet(src, dst, b"p1").unwrap());
        let mut got_p1 = false;
        for _ in 0..80 {
            stack.step(&mock, &ctx, &handle);
            while let Some(pkt) = mock.take_to_host() {
                if let Some(p) = parse_ip_packet(&pkt) {
                    if p.payload == b"p1" {
                        got_p1 = true;
                    }
                }
            }
            if got_p1 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(got_p1);
        assert_eq!(assoc_count.load(Ordering::SeqCst), 1);

        // 2. Hot reload an unrelated rule AND update latency on another node.
        let mut other_updated = other_node.clone();
        other_updated.latency_ms = Some(77);
        let unrelated_rule = proxyfilter_core::RoutingRule {
            id: "unrelated".into(),
            name: "Unrelated".into(),
            enabled: true,
            priority: 10,
            cidrs: vec!["198.51.100.250/32".into()],
            action: RuleAction::Block,
            ..Default::default()
        };
        ctx.rules.hot_reload(
            vec![unrelated_rule],
            vec![main_node.clone(), other_updated],
            RuleAction::Proxy("main-socks".into()),
        );

        mock.inject_from_host(build_udp_packet(src, dst, b"p2-keepalive").unwrap());
        let mut got_p2 = false;
        for _ in 0..80 {
            stack.step(&mock, &ctx, &handle);
            while let Some(pkt) = mock.take_to_host() {
                if let Some(p) = parse_ip_packet(&pkt) {
                    if p.payload == b"p2-keepalive" {
                        got_p2 = true;
                    }
                }
            }
            if got_p2 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(got_p2);
        assert_eq!(
            assoc_count.load(Ordering::SeqCst),
            1,
            "unrelated hot reload must preserve the live UDP ASSOCIATE without reconnecting"
        );
        assert_eq!(udp_rx_count.load(Ordering::SeqCst), 2);

        // 3. Change target rule to Block -> session must be immediately evicted and blocked.
        let block_target = proxyfilter_core::RoutingRule {
            id: "block-target".into(),
            name: "Block Target".into(),
            enabled: true,
            priority: 200,
            cidrs: vec!["203.0.113.42/32".into()],
            action: RuleAction::Block,
            ..Default::default()
        };
        ctx.rules.hot_reload(
            vec![block_target],
            vec![main_node],
            RuleAction::Proxy("main-socks".into()),
        );

        mock.inject_from_host(build_udp_packet(src, dst, b"p3-must-block").unwrap());
        stack.step(&mock, &ctx, &handle);
        assert_unreachable(
            &mock
                .take_to_host()
                .expect("blocking rule must immediately evict session and reply unreachable"),
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert_eq!(
            udp_rx_count.load(Ordering::SeqCst),
            2,
            "blocked datagram must not reach the upstream SOCKS5 relay"
        );
        assert_eq!(ctx.telemetry.snapshot(5).blocked_connections, 1);

        let _ = done_tx.send(());
        socks_task.await.unwrap();
    }

    #[tokio::test]
    async fn pmtud_ipv4_df_probe_emits_icmp_frag_needed_and_df0_passes() {
        let socks_node = proxy_node(
            "socks-pmtud",
            ProxyProtocol::Socks5,
            SocketAddr::from(([127, 0, 0, 1], 1080)),
            true,
        );
        let ss_node = ProxyNode {
            protocol: ProxyProtocol::Shadowsocks,
            cipher: Some(proxyfilter_core::ShadowsocksCipher::Aes256Gcm),
            password: Some("pw".into()),
            ..socks_node.clone()
        };
        assert_eq!(effective_udp_mtu(&RuleAction::Direct, None, false), 1500);
        assert_eq!(
            effective_udp_mtu(&RuleAction::DirectNic("eth0".into()), None, true),
            1500
        );
        assert_eq!(
            effective_udp_mtu(
                &RuleAction::Proxy("s".into()),
                Some(&UpstreamRoute::direct(socks_node.clone())),
                false
            ),
            1452
        );
        assert_eq!(
            effective_udp_mtu(
                &RuleAction::Proxy("s".into()),
                Some(&UpstreamRoute::direct(socks_node.clone())),
                true
            ),
            1440
        );
        assert_eq!(
            effective_udp_mtu(
                &RuleAction::Proxy("ss".into()),
                Some(&UpstreamRoute::direct(ss_node.clone())),
                false
            ),
            1420
        );
        assert_eq!(
            effective_udp_mtu(
                &RuleAction::Proxy("ss".into()),
                Some(&UpstreamRoute::direct(ss_node)),
                true
            ),
            1400
        );

        let ctx = make_ctx_with(
            vec![socks_node],
            RuleAction::Proxy("socks-pmtud".into()),
            DnsAndLeakConfig::default(),
            AdvancedProtectionConfig::default(),
        );
        let mock = MockTunDevice::new(1500);
        let mut stack = TunStack::new(&TunConfig::default());
        let handle = tokio::runtime::Handle::current();

        // Simulate RakNet 1492-byte MTU probe (20 IP + 8 UDP + 1464 payload = 1492) with DF=1.
        let src = SocketAddr::from(([198, 18, 0, 2], 7553));
        let dst = SocketAddr::from(([203, 0, 113, 88], 19132));
        let mut probe_df1 = build_udp_packet(src, dst, &[0xEE; 1464]).unwrap();
        assert_eq!(probe_df1.len(), 1492);
        probe_df1[6] |= 0x40; // Set IPv4 DF bit
        probe_df1[10..12].fill(0);
        let ip_csum = internet_checksum(0, &probe_df1[..20]);
        probe_df1[10..12].copy_from_slice(&ip_csum.to_be_bytes());

        mock.inject_from_host(probe_df1);
        stack.step(&mock, &ctx, &handle);

        let icmp = mock
            .take_to_host()
            .expect("DF=1 UDP probe exceeding SOCKS5 effective MTU must emit ICMP Frag Needed");
        let ip = Ipv4Packet::new_checked(&icmp[..]).unwrap();
        assert!(ip.verify_checksum());
        assert_eq!(icmp[9], 1, "protocol must be ICMPv4");
        assert_eq!(icmp[20], 3, "ICMP Type must be Destination Unreachable (3)");
        assert_eq!(icmp[21], 4, "ICMP Code must be Fragmentation Needed (4)");
        assert_eq!(
            u16::from_be_bytes([icmp[26], icmp[27]]),
            1452,
            "Next-Hop MTU must advertise SOCKS5 IPv4 effective MTU (1452)"
        );
        assert_eq!(internet_checksum(0, &icmp[20..]), 0);
        assert!(icmp.len() <= 576);

        // A DF=0 1492-byte IPv4 UDP packet must NOT trigger ICMP Frag Needed.
        let probe_df0 = build_udp_packet(src, dst, &[0xDD; 1464]).unwrap();
        assert_eq!(probe_df0[6] & 0x40, 0);
        mock.inject_from_host(probe_df0);
        stack.step(&mock, &ctx, &handle);
        assert!(
            mock.take_to_host().is_none(),
            "DF=0 packet must not emit ICMP Fragmentation Needed"
        );
    }

    #[tokio::test]
    async fn unmapped_fakeip_repeated_udp_datagrams_never_send_icmp_unreachable() {
        let dns_srv_cfg = proxyfilter_core::DnsServerConfig {
            enabled: true,
            mode: proxyfilter_core::DnsServerMode::FakeIp,
            ..Default::default()
        };
        let dns_svc = Arc::new(
            crate::dns::DnsService::new(&dns_srv_cfg, false, OutboundGuard::None).unwrap(),
        );

        let ctx = make_ctx(RuleAction::Direct, DnsAndLeakConfig::default());
        let mock = MockTunDevice::new(1500);
        let mut stack = TunStack::new(&TunConfig::default());
        let handle = tokio::runtime::Handle::current();

        let src = SocketAddr::from(([198, 18, 0, 2], 43001));
        // An unmapped address inside the default FakeIP pool (198.18.0.0/15, not the .1 gateway).
        let unmapped_fake = SocketAddr::from(([198, 18, 200, 55], 443));
        assert!(matches!(
            crate::dns::restore(Some(&dns_svc), unmapped_fake.ip()),
            crate::dns::FakeLookup::Unmapped
        ));

        let pkt1 = build_udp_packet(src, unmapped_fake, b"first-unmapped").unwrap();
        let dgram1 = InboundUdpDatagram::from_packet(&pkt1, b"first-unmapped");
        let outcome = start_udp_flow_with_dns(
            (src, unmapped_fake),
            None,
            vec![dgram1],
            &ctx,
            &handle,
            OutboundGuard::None,
            &stack.udp_reply_tx,
            &stack.wake,
            &mut stack.eim_transports,
            Some(dns_svc),
        );
        assert!(
            matches!(
                outcome,
                UdpOutcome::Refused {
                    send_unreachable: false
                }
            ),
            "unmapped FakeIP must refuse silently without ICMP Port Unreachable"
        );
        stack.refuse_udp((src, unmapped_fake), Some(b"first-unmapped"), false);
        assert!(
            mock.take_to_host().is_none(),
            "first unmapped FakeIP packet must not emit ICMP unreachable"
        );

        // Send 2nd and 3rd datagrams hitting the negative refused cache -> still NO ICMP unreachable!
        for payload in [b"second-unmapped".as_slice(), b"third-unmapped".as_slice()] {
            mock.inject_from_host(build_udp_packet(src, unmapped_fake, payload).unwrap());
            stack.step(&mock, &ctx, &handle);
            assert!(
                mock.take_to_host().is_none(),
                "repeated unmapped FakeIP datagrams must never emit ICMP Port Unreachable"
            );
        }
    }

    #[tokio::test]
    async fn udp_443_quic_policy_blocks_quic_and_allows_non_quic_payloads() {
        let dns = DnsAndLeakConfig {
            quic_policy: QuicFallbackPolicy::DropUdp443ToForceTcp,
            ..Default::default()
        };
        let ctx = make_ctx(RuleAction::Direct, dns);
        let mock = MockTunDevice::new(1500);
        let mut stack = TunStack::new(&TunConfig::default());
        let handle = tokio::runtime::Handle::current();

        // STUN Binding Request and DTLS ClientHello on UDP:443 must pass through.
        let stun_payload = [0x00, 0x01, 0x00, 0x00, 0x21, 0x12, 0xA4, 0x42];
        let dtls_payload = [0x16, 0xFE, 0xFD, 0x00, 0x00, 0x00, 0x00, 0x00];
        let stun_key = (
            SocketAddr::from(([198, 18, 0, 2], 43100)),
            SocketAddr::from(([1, 1, 1, 1], 443)),
        );
        let dtls_key = (
            SocketAddr::from(([198, 18, 0, 2], 43101)),
            SocketAddr::from(([1, 1, 1, 1], 443)),
        );
        mock.inject_from_host(build_udp_packet(stun_key.0, stun_key.1, &stun_payload).unwrap());
        mock.inject_from_host(build_udp_packet(dtls_key.0, dtls_key.1, &dtls_payload).unwrap());
        stack.step(&mock, &ctx, &handle);
        assert_eq!(ctx.telemetry.snapshot(5).blocked_connections, 0);
        assert!(stack.udp_sessions.contains_key(&stun_key));
        assert!(stack.udp_sessions.contains_key(&dtls_key));
        assert!(!stack.udp_sessions[&stun_key].is_quic);
        assert!(!stack.udp_sessions[&dtls_key].is_quic);

        // QUIC Long Header on UDP:443 must be blocked with RuleSource::UdpPolicy.
        let quic_payload = [0xC0, 0x00, 0x00, 0x00, 0x01, 0x08];
        let quic_key = (
            SocketAddr::from(([198, 18, 0, 2], 43102)),
            SocketAddr::from(([1, 1, 1, 1], 443)),
        );
        mock.inject_from_host(build_udp_packet(quic_key.0, quic_key.1, &quic_payload).unwrap());
        stack.step(&mock, &ctx, &handle);
        let snap = ctx.telemetry.snapshot(5);
        assert_eq!(snap.blocked_connections, 1);
        assert!(
            snap.recent_connections
                .iter()
                .any(|c| c.src_addr == quic_key.0.to_string()
                    && c.rule_source == RuleSource::UdpPolicy),
            "expected blocked QUIC UDP:443 flow attributed to RuleSource::UdpPolicy"
        );
        assert!(!stack.udp_sessions.contains_key(&quic_key));

        // Hot-reload test: start a QUIC session under FollowRules, then toggle DropUdp443ToForceTcp.
        let ctx_reload = make_ctx(RuleAction::Direct, DnsAndLeakConfig::default());
        let mut stack_reload = TunStack::new(&TunConfig::default());
        mock.inject_from_host(build_udp_packet(stun_key.0, stun_key.1, &stun_payload).unwrap());
        mock.inject_from_host(build_udp_packet(quic_key.0, quic_key.1, &quic_payload).unwrap());
        stack_reload.step(&mock, &ctx_reload, &handle);
        assert!(stack_reload.udp_sessions.contains_key(&stun_key));
        assert!(stack_reload.udp_sessions.contains_key(&quic_key));
        ctx_reload.dns_cfg.store(Arc::new(DnsAndLeakConfig {
            quic_policy: QuicFallbackPolicy::DropUdp443ToForceTcp,
            ..Default::default()
        }));
        stack_reload.step(&mock, &ctx_reload, &handle);
        assert!(
            stack_reload.udp_sessions.contains_key(&stun_key),
            "non-QUIC UDP:443 session must survive enabling DropUdp443ToForceTcp"
        );
        assert!(
            !stack_reload.udp_sessions.contains_key(&quic_key),
            "QUIC UDP:443 session must be evicted when enabling DropUdp443ToForceTcp"
        );
    }

    #[tokio::test]
    async fn start_udp_flow_respawns_closed_eim_transport_without_blackhole() {
        let echo = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let echo_addr = echo.local_addr().unwrap();
        let ctx = make_ctx(RuleAction::Direct, DnsAndLeakConfig::default());
        let rt = tokio::runtime::Handle::current();
        let (reply_tx, _reply_rx) = mpsc::channel(8);
        let wake: Waker = Arc::new(|| {});

        let src: SocketAddr = "127.0.0.1:43500".parse().unwrap();
        let transport_key = EimTransportKey {
            app_src: src,
            outbound: eim::UdpOutboundKey::Direct,
        };
        let mut eim_transports = HashMap::new();
        // Inject a just-closed handle with the same key and verify respawn succeeds.
        eim_transports.insert(
            transport_key.clone(),
            eim::EimTransportHandle::closed_for_test(),
        );
        let dgram = InboundUdpDatagram {
            payload: b"hello-respawn".to_vec(),
            df_set: false,
            orig_len: 41,
            orig_prefix: Vec::new(),
        };
        let UdpOutcome::Started { entry, .. } = start_udp_flow_with_dns(
            (src, echo_addr),
            None,
            vec![dgram],
            &ctx,
            &rt,
            OutboundGuard::None,
            &reply_tx,
            &wake,
            &mut eim_transports,
            None,
        ) else {
            panic!("expected Started after respawning closed transport");
        };
        assert!(!entry.is_closed());
        let mut buf = [0u8; 32];
        let (n, _) = tokio::time::timeout(Duration::from_secs(2), echo.recv_from(&mut buf))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(&buf[..n], b"hello-respawn");
    }

    #[test]
    fn effective_udp_mtu_with_physical_respects_pppoe_vpn_and_min_bounds() {
        let socks_node = proxy_node(
            "socks-mtu",
            ProxyProtocol::Socks5,
            SocketAddr::from(([127, 0, 0, 1], 1080)),
            true,
        );
        let ss_node = ProxyNode {
            protocol: ProxyProtocol::Shadowsocks,
            cipher: Some(proxyfilter_core::ShadowsocksCipher::Aes256Gcm),
            password: Some("pw".into()),
            ..socks_node.clone()
        };
        let socks_route = UpstreamRoute::direct(socks_node);
        let ss_route = UpstreamRoute::direct(ss_node);

        // None or jumbo (>1500) caps base at 1500.
        assert_eq!(
            effective_udp_mtu_with_physical(&RuleAction::Direct, None, false, Some(9000)),
            1500
        );
        assert_eq!(
            effective_udp_mtu_with_physical(&RuleAction::Direct, None, false, Some(1492)),
            1492
        );
        // PPPoE 1492 minus SOCKS5 v4 (48) / SS v4 (80).
        assert_eq!(
            effective_udp_mtu_with_physical(
                &RuleAction::Proxy("s".into()),
                Some(&socks_route),
                false,
                Some(1492)
            ),
            1444
        );
        assert_eq!(
            effective_udp_mtu_with_physical(
                &RuleAction::Proxy("ss".into()),
                Some(&ss_route),
                false,
                Some(1492)
            ),
            1412
        );
        // VPN 1400 IPv6 SS clamps cleanly to IPv6 minimum MTU 1280.
        assert_eq!(
            effective_udp_mtu_with_physical(
                &RuleAction::Proxy("ss".into()),
                Some(&ss_route),
                true,
                Some(1400)
            ),
            1300
        );
        assert_eq!(
            effective_udp_mtu_with_physical(
                &RuleAction::Proxy("ss".into()),
                Some(&ss_route),
                true,
                Some(1320)
            ),
            1280
        );
    }

    #[test]
    fn parse_ip_packet_skips_bounded_ipv6_ext_headers_and_preserves_fragment_detection() {
        let src: SocketAddr = "[2001:db8::1]:40000".parse().unwrap();
        let dst: SocketAddr = "[2001:db8::2]:19132".parse().unwrap();
        let payload = b"mcbe-ext";
        let base = build_udp_packet(src, dst, payload).unwrap();
        let udp_slice = &base[40..];

        // Hop-by-Hop (0, 8 bytes) -> Destination Options (60, 8 bytes) -> UDP (17).
        let mut ext = Vec::new();
        ext.extend_from_slice(&[60, 0, 0, 0, 0, 0, 0, 0]);
        ext.extend_from_slice(&[17, 0, 0, 0, 0, 0, 0, 0]);
        let mut pkt = vec![0u8; 40 + ext.len() + udp_slice.len()];
        pkt[..40].copy_from_slice(&base[..40]);
        pkt[4..6].copy_from_slice(&((ext.len() + udp_slice.len()) as u16).to_be_bytes());
        pkt[6] = 0; // Hop-by-Hop
        pkt[40..40 + ext.len()].copy_from_slice(&ext);
        pkt[40 + ext.len()..].copy_from_slice(udp_slice);

        let parsed = parse_ip_packet(&pkt).expect("IPv6 packet with valid ext headers must parse");
        assert_eq!(parsed.proto, 17);
        assert_eq!(parsed.src, src);
        assert_eq!(parsed.dst, dst);
        assert_eq!(parsed.payload, payload);

        // Hop-by-Hop (0) -> Fragment (44): skip returns (44, _), parse_ip_packet returns None.
        let mut frag_pkt = vec![0u8; 40 + 8 + 8 + udp_slice.len()];
        frag_pkt[..40].copy_from_slice(&base[..40]);
        frag_pkt[4..6].copy_from_slice(&((16 + udp_slice.len()) as u16).to_be_bytes());
        frag_pkt[6] = 0;
        frag_pkt[40..48].copy_from_slice(&[44, 0, 0, 0, 0, 0, 0, 0]);
        frag_pkt[48..56].copy_from_slice(&[17, 0, 0, 1, 0, 0, 0, 1]);
        frag_pkt[56..].copy_from_slice(udp_slice);
        let (nh, rest) =
            skip_ipv6_ext_headers(frag_pkt[6], &frag_pkt[40..]).expect("fragment header preserved");
        assert_eq!(nh, 44);
        assert!(rest.len() >= 8);
        assert!(parse_ip_packet(&frag_pkt).is_none());

        // > 8 chained extension headers must be rejected cleanly (bounded loop).
        let mut too_many = vec![0u8; 40 + 9 * 8 + udp_slice.len()];
        too_many[..40].copy_from_slice(&base[..40]);
        too_many[4..6].copy_from_slice(&((9 * 8 + udp_slice.len()) as u16).to_be_bytes());
        too_many[6] = 60;
        for i in 0..9 {
            let off = 40 + i * 8;
            too_many[off] = if i == 8 { 17 } else { 60 };
        }
        too_many[40 + 9 * 8..].copy_from_slice(udp_slice);
        assert!(skip_ipv6_ext_headers(too_many[6], &too_many[40..]).is_none());
        assert!(parse_ip_packet(&too_many).is_none());
    }

    #[test]
    fn queue_phy_recycles_buffers_and_releases_when_idle() {
        let mut phy = QueuePhy::new(1500);
        let sample = vec![0x45u8; 64];

        // Queue and receive a packet, then recycle the previous rx_current on the next turn.
        let pkt1 = phy.copy_from_slice(&sample);
        let ptr1 = pkt1.as_ptr();
        phy.rx_queue.push_back(pkt1);
        let (rx, tx) = phy.receive(SmolInstant::from_millis(0)).unwrap();
        rx.consume(|bytes| assert_eq!(bytes, sample.as_slice()));
        tx.consume(48, |buf| buf.fill(0xAA));

        let pkt2 = phy.copy_from_slice(&sample);
        phy.rx_queue.push_back(pkt2);
        let (rx, _tx) = phy.receive(SmolInstant::from_millis(1)).unwrap();
        rx.consume(|bytes| assert_eq!(bytes, sample.as_slice()));
        // pkt1 moved back into the pool after pkt2 replaced rx_current.
        assert_eq!(phy.pool.len(), 1);
        let reused = phy.copy_from_slice(&sample);
        assert_eq!(reused.as_ptr(), ptr1);
        phy.recycle(reused);

        // TX recycle reuses buffers and respects QUEUE_PHY_POOL_CAP.
        let out = phy.tx_queue.pop_front().unwrap();
        phy.recycle(out);
        assert!(phy.pool.len() <= QUEUE_PHY_POOL_CAP);
        for _ in 0..QUEUE_PHY_POOL_CAP + 16 {
            phy.recycle(vec![0u8; 64]);
        }
        assert_eq!(phy.pool.len(), QUEUE_PHY_POOL_CAP);

        // Oversized buffers are dropped instead of pinned in the pool.
        phy.recycle(vec![0u8; 1500 + 256]);
        assert_eq!(phy.pool.len(), QUEUE_PHY_POOL_CAP);

        // Idle cleanup releases both the pool and rx_current.
        phy.clear_idle_pool();
        assert!(phy.pool.is_empty());
        assert_eq!(phy.rx_current.capacity(), 0);
    }
}
