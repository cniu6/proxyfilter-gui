//! Real UDP relay & NAT mapping (EIM / Full-Cone) probe for SOCKS5,
//! Shadowsocks and VPN nodes.
//!
//! Uses RFC 5389 STUN Binding Requests sent through the node's own UDP relay
//! socket to verify actual bidirectional UDP forwarding and compare the mapped
//! external address across two independent STUN destinations. Falls back to
//! a minimal UDP DNS query when STUN itself is blocked or unreachable.

use crate::dns::resolve_node;
use crate::mixed::udp::wire;
use crate::nic::{bind_udp_interface, connect_tcp_interface};
use crate::udp_socket::{
    configure_tcp_keepalive, configure_udp_socket, resolve_socks5_relay_host,
    socks5_udp_associate_zero,
};
use crate::upstream::{shadowsocks, socks5, Credentials};
use crate::{LoopGuard, UdpProbeOutcome};
use anyhow::{anyhow, Result};
use proxyfilter_core::{nic_members, NicMissingPolicy, ProxyNode, ProxyProtocol};
use ring::rand::{SecureRandom, SystemRandom};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use tokio::net::{TcpSocket, TcpStream, UdpSocket};
use tokio::time::timeout;

const RESOLVE_TIMEOUT: Duration = Duration::from_secs(3);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(3);
const STUN_ATTEMPT_TIMEOUT: Duration = Duration::from_millis(1500);
const STUN_TOTAL_BUDGET: Duration = Duration::from_millis(3500);
const DNS_FALLBACK_TIMEOUT: Duration = Duration::from_millis(1500);

const STUN_BINDING_REQUEST: u16 = 0x0001;
const STUN_BINDING_SUCCESS: u16 = 0x0101;
const STUN_MAGIC_COOKIE: u32 = 0x2112_A442;
const STUN_ATTR_MAPPED_ADDRESS: u16 = 0x0001;
const STUN_ATTR_XOR_MAPPED_ADDRESS: u16 = 0x0020;

/// Public STUN endpoints used to check UDP forwarding and EIM/Full-Cone mapping.
const DEFAULT_STUN_TARGETS: [SocketAddr; 2] = [
    SocketAddr::new(IpAddr::V4(Ipv4Addr::new(162, 159, 207, 0)), 3478),
    SocketAddr::new(IpAddr::V4(Ipv4Addr::new(74, 125, 250, 129)), 19302),
];

/// Fallback plain-UDP DNS resolver used only when STUN #1 gets no reply.
const DEFAULT_DNS_FALLBACK: SocketAddr = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(1, 1, 1, 1)), 53);

enum ProbeRelay {
    Socks5 {
        _ctl: TcpStream,
        sock: UdpSocket,
    },
    Shadowsocks {
        sock: UdpSocket,
        session: shadowsocks::UdpSession,
    },
    /// A socket on the VPN address, signed in to the node.
    Vpn(crate::vpn::VpnRelay),
}

impl ProbeRelay {
    async fn send_to(&self, target: SocketAddr, payload: &[u8]) -> Result<()> {
        match self {
            Self::Socks5 { sock, .. } => {
                let hdr = wire::header(target);
                let mut frame = Vec::with_capacity(hdr.len() + payload.len());
                frame.extend_from_slice(&hdr);
                frame.extend_from_slice(payload);
                sock.send(&frame).await?;
                Ok(())
            }
            Self::Shadowsocks { sock, session } => {
                let host = target.ip().to_canonical().to_string();
                let sealed = session.seal(&host, target.port(), payload)?;
                sock.send(&sealed).await?;
                Ok(())
            }
            Self::Vpn(relay) => {
                let host = target.ip().to_canonical().to_string();
                relay.send_to(&host, target.port(), payload).await
            }
        }
    }

    async fn recv_payload(&self, buf: &mut [u8]) -> Result<Vec<u8>> {
        match self {
            Self::Socks5 { sock, .. } => loop {
                let n = sock.recv(buf).await?;
                if let Some(dgram) = wire::Datagram::parse_raw(&buf[..n]) {
                    return Ok(dgram.payload.to_vec());
                }
            },
            Self::Shadowsocks { sock, session } => loop {
                let n = sock.recv(buf).await?;
                if let Some((_addr, payload)) = session.open(&buf[..n]) {
                    return Ok(payload);
                }
            },
            Self::Vpn(relay) => loop {
                let n = std::future::poll_fn(|cx| relay.poll_recv_framed(cx, buf)).await?;
                if let Some(dgram) = wire::Datagram::parse_raw(&buf[..n]) {
                    return Ok(dgram.payload.to_vec());
                }
            },
        }
    }
}

/// Build a 20-byte RFC 5389 STUN Binding Request.
pub(crate) fn build_stun_binding_request(txid: [u8; 12]) -> [u8; 20] {
    let mut pkt = [0u8; 20];
    pkt[0..2].copy_from_slice(&STUN_BINDING_REQUEST.to_be_bytes());
    pkt[2..4].copy_from_slice(&0u16.to_be_bytes());
    pkt[4..8].copy_from_slice(&STUN_MAGIC_COOKIE.to_be_bytes());
    pkt[8..20].copy_from_slice(&txid);
    pkt
}

/// Parse `XOR-MAPPED-ADDRESS` (preferred) or `MAPPED-ADDRESS` from an RFC 5389
/// STUN Binding Success Response matching `expected_txid`.
pub(crate) fn parse_stun_mapped_address(
    pkt: &[u8],
    expected_txid: &[u8; 12],
) -> Option<SocketAddr> {
    if pkt.len() < 20 {
        return None;
    }
    let msg_type = u16::from_be_bytes([pkt[0], pkt[1]]);
    let msg_len = u16::from_be_bytes([pkt[2], pkt[3]]) as usize;
    let cookie = u32::from_be_bytes([pkt[4], pkt[5], pkt[6], pkt[7]]);
    if msg_type != STUN_BINDING_SUCCESS
        || cookie != STUN_MAGIC_COOKIE
        || &pkt[8..20] != expected_txid
    {
        return None;
    }
    let end = 20usize.checked_add(msg_len)?.min(pkt.len());
    let mut at = 20usize;
    let mut fallback: Option<SocketAddr> = None;
    let cookie_bytes = STUN_MAGIC_COOKIE.to_be_bytes();
    while at + 4 <= end {
        let attr_type = u16::from_be_bytes([pkt[at], pkt[at + 1]]);
        let attr_len = u16::from_be_bytes([pkt[at + 2], pkt[at + 3]]) as usize;
        let val_start = at + 4;
        let val_end = val_start.checked_add(attr_len)?;
        if val_end > end {
            break;
        }
        let val = &pkt[val_start..val_end];
        if attr_type == STUN_ATTR_XOR_MAPPED_ADDRESS && val.len() >= 4 {
            let port = u16::from_be_bytes([val[2], val[3]]) ^ (STUN_MAGIC_COOKIE >> 16) as u16;
            match val[1] {
                0x01 if val.len() >= 8 => {
                    let ip = Ipv4Addr::new(
                        val[4] ^ cookie_bytes[0],
                        val[5] ^ cookie_bytes[1],
                        val[6] ^ cookie_bytes[2],
                        val[7] ^ cookie_bytes[3],
                    );
                    return Some(SocketAddr::new(IpAddr::V4(ip), port));
                }
                0x02 if val.len() >= 20 => {
                    let mut octets = [0u8; 16];
                    for (i, b) in octets.iter_mut().enumerate() {
                        let mask = if i < 4 {
                            cookie_bytes[i]
                        } else {
                            expected_txid[i - 4]
                        };
                        *b = val[4 + i] ^ mask;
                    }
                    let ip = IpAddr::V6(Ipv6Addr::from(octets)).to_canonical();
                    return Some(SocketAddr::new(ip, port));
                }
                _ => {}
            }
        } else if attr_type == STUN_ATTR_MAPPED_ADDRESS && fallback.is_none() && val.len() >= 4 {
            let port = u16::from_be_bytes([val[2], val[3]]);
            match val[1] {
                0x01 if val.len() >= 8 => {
                    let ip = Ipv4Addr::new(val[4], val[5], val[6], val[7]);
                    fallback = Some(SocketAddr::new(IpAddr::V4(ip), port));
                }
                0x02 if val.len() >= 20 => {
                    let mut octets = [0u8; 16];
                    octets.copy_from_slice(&val[4..20]);
                    let ip = IpAddr::V6(Ipv6Addr::from(octets)).to_canonical();
                    fallback = Some(SocketAddr::new(ip, port));
                }
                _ => {}
            }
        }
        // STUN attributes are padded to 4-byte boundaries.
        let padded = (attr_len + 3) & !3;
        at = val_start.checked_add(padded)?;
    }
    fallback
}

/// Minimal standard UDP DNS query for `.` (NS, IN).
pub(crate) fn build_dns_fallback_query(txid: u16) -> Vec<u8> {
    let mut q = Vec::with_capacity(17);
    q.extend_from_slice(&txid.to_be_bytes());
    q.extend_from_slice(&[0x01, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00]);
    q.extend_from_slice(&[0x00, 0x00, 0x02, 0x00, 0x01]);
    q
}

pub(crate) fn matches_dns_reply(pkt: &[u8], txid: u16) -> bool {
    pkt.len() >= 12 && u16::from_be_bytes([pkt[0], pkt[1]]) == txid && (pkt[2] & 0x80) != 0
}

fn random_bytes<const N: usize>() -> Result<[u8; N]> {
    let mut out = [0u8; N];
    let rng = SystemRandom::new();
    rng.fill(&mut out)
        .map_err(|_| anyhow!("CSPRNG failed to generate probe transaction id"))?;
    Ok(out)
}

async fn connect_tcp_to_hop(
    target: SocketAddr,
    bind_nic_id: Option<&str>,
    local: SocketAddr,
    guard: &LoopGuard,
) -> Result<TcpStream> {
    if guard
        .check_listener_loop(&target.ip().to_string(), target.port(), local)
        .is_some()
    {
        return Err(anyhow!("node targets local listener"));
    }
    let started = AtomicBool::new(false);
    let prepare = |socket: &TcpSocket, bound: bool| {
        guard.socket_guard(bound).protect(socket, target)?;
        started.store(true, Ordering::Relaxed);
        Ok(())
    };
    let dial = async {
        match bind_nic_id {
            None => {
                let socket = if target.is_ipv4() {
                    TcpSocket::new_v4()?
                } else {
                    TcpSocket::new_v6()?
                };
                prepare(&socket, false)?;
                Ok(socket.connect(target).await?)
            }
            Some(id) => {
                let each = CONNECT_TIMEOUT / nic_members(id).len().max(1) as u32;
                connect_tcp_interface(target, id, NicMissingPolicy::Block, each, prepare)
                    .await
                    .and_then(|res| res.map_err(Into::into))
            }
        }
    };
    timeout(CONNECT_TIMEOUT, dial)
        .await
        .map_err(|_| anyhow!("TCP control connect timed out"))?
}

async fn open_udp_socket_for_hop(
    hop: SocketAddr,
    bind_ip: IpAddr,
    bind_nic_id: Option<&str>,
    guard: &LoopGuard,
) -> Result<UdpSocket> {
    let sock = match bind_nic_id {
        Some(id) => {
            let member = crate::nic::resolve_interface(hop, id).await;
            bind_udp_interface(hop, &member).await?
        }
        None => {
            let bind_addr = SocketAddr::new(bind_ip.to_canonical(), 0);
            let sock = UdpSocket::bind(bind_addr).await?;
            guard.socket_guard(false).protect(&sock, hop)?;
            sock
        }
    };
    configure_udp_socket(&sock);
    Ok(sock)
}

fn any_ip_for(addr: SocketAddr) -> IpAddr {
    if addr.ip().to_canonical().is_ipv4() {
        Ipv4Addr::UNSPECIFIED.into()
    } else {
        Ipv6Addr::UNSPECIFIED.into()
    }
}

/// Probe real bidirectional UDP forwarding and NAT mapping behavior for `node`
/// against default public STUN servers (with plain-UDP DNS fallback).
pub async fn probe_node_udp(
    node: &ProxyNode,
    local: SocketAddr,
    guard: &LoopGuard,
) -> UdpProbeOutcome {
    probe_node_udp_with_targets(
        node,
        local,
        guard,
        &DEFAULT_STUN_TARGETS,
        Some(DEFAULT_DNS_FALLBACK),
    )
    .await
}

/// Probe UDP forwarding through `node` against explicit STUN and optional DNS
/// fallback endpoints. Kept public within the crate for isolated loopback tests.
pub async fn probe_node_udp_with_targets(
    node: &ProxyNode,
    local: SocketAddr,
    guard: &LoopGuard,
    stun_targets: &[SocketAddr],
    dns_fallback: Option<SocketAddr>,
) -> UdpProbeOutcome {
    if !node.supports_udp || !node.protocol.supports_mixed_udp() {
        return UdpProbeOutcome::Unsupported;
    }
    if node.protocol.is_vpn() {
        let route = proxyfilter_core::UpstreamRoute::direct(node.clone());
        let relay = match crate::mixed::node_tunnel::vpn_link(&route, guard).await {
            Ok(link) => link.relay(),
            Err(_) => return UdpProbeOutcome::Failed,
        };
        let Ok(relay) = relay else {
            return UdpProbeOutcome::Failed;
        };
        return run_stun_probe(&ProbeRelay::Vpn(relay), stun_targets, dns_fallback).await;
    }
    let host = proxyfilter_core::bare_ip_host(&node.host);
    let targets = match timeout(RESOLVE_TIMEOUT, resolve_node(node, host, node.port)).await {
        Ok(Ok(list)) if !list.is_empty() => list,
        _ => return UdpProbeOutcome::Failed,
    };
    let mut last_outcome = UdpProbeOutcome::Failed;
    for hop in targets.into_iter().take(4) {
        if guard
            .check_listener_loop(&hop.ip().to_string(), hop.port(), local)
            .is_some()
        {
            return UdpProbeOutcome::Failed;
        }
        let relay = match open_relay(node, hop, local, guard).await {
            Ok(relay) => relay,
            Err(outcome) => {
                last_outcome = outcome;
                if outcome == UdpProbeOutcome::RelayRefused {
                    return outcome;
                }
                continue;
            }
        };
        return run_stun_probe(&relay, stun_targets, dns_fallback).await;
    }
    last_outcome
}

async fn open_relay(
    node: &ProxyNode,
    hop: SocketAddr,
    local: SocketAddr,
    guard: &LoopGuard,
) -> std::result::Result<ProbeRelay, UdpProbeOutcome> {
    match node.protocol {
        ProxyProtocol::Socks5 => {
            let mut ctl = connect_tcp_to_hop(hop, node.bind_nic_id.as_deref(), local, guard)
                .await
                .map_err(|_| UdpProbeOutcome::Failed)?;
            configure_tcp_keepalive(&ctl);
            let assoc_host = socks5_udp_associate_zero(hop);
            let assoc = timeout(
                CONNECT_TIMEOUT,
                socks5::request(
                    &mut ctl,
                    Credentials::of(node),
                    socks5::UDP_ASSOCIATE,
                    assoc_host,
                    0,
                ),
            )
            .await;
            let (bnd_host, bnd_port) = match assoc {
                Ok(Ok(pair)) => pair,
                Ok(Err(_)) => return Err(UdpProbeOutcome::RelayRefused),
                Err(_) => return Err(UdpProbeOutcome::Timeout),
            };
            if bnd_port == 0 {
                return Err(UdpProbeOutcome::RelayRefused);
            }
            let relay_ip = resolve_socks5_relay_host(&bnd_host, &node.host, hop.ip())
                .map_err(|_| UdpProbeOutcome::RelayRefused)?;
            let relay_addr = SocketAddr::new(relay_ip, bnd_port);
            if guard
                .check_listener_loop(&relay_addr.ip().to_string(), relay_addr.port(), local)
                .is_some()
            {
                return Err(UdpProbeOutcome::Failed);
            }
            let bind_ip = ctl
                .local_addr()
                .ok()
                .map(|a| a.ip().to_canonical())
                .filter(|ip| ip.is_ipv4() == relay_addr.ip().to_canonical().is_ipv4())
                .unwrap_or_else(|| any_ip_for(relay_addr));
            let sock =
                open_udp_socket_for_hop(relay_addr, bind_ip, node.bind_nic_id.as_deref(), guard)
                    .await
                    .map_err(|_| UdpProbeOutcome::Failed)?;
            if let Ok(local_udp) = sock.local_addr() {
                if SocketAddr::new(local_udp.ip().to_canonical(), local_udp.port()) == relay_addr {
                    return Err(UdpProbeOutcome::Failed);
                }
            }
            sock.connect(relay_addr)
                .await
                .map_err(|_| UdpProbeOutcome::Failed)?;
            Ok(ProbeRelay::Socks5 { _ctl: ctl, sock })
        }
        ProxyProtocol::Shadowsocks => {
            let session =
                shadowsocks::UdpSession::from_node(node).map_err(|_| UdpProbeOutcome::Failed)?;
            let sock =
                open_udp_socket_for_hop(hop, any_ip_for(hop), node.bind_nic_id.as_deref(), guard)
                    .await
                    .map_err(|_| UdpProbeOutcome::Failed)?;
            sock.connect(hop)
                .await
                .map_err(|_| UdpProbeOutcome::Failed)?;
            Ok(ProbeRelay::Shadowsocks { sock, session })
        }
        _ => Err(UdpProbeOutcome::Unsupported),
    }
}

async fn send_stun_once(
    relay: &ProbeRelay,
    target: SocketAddr,
    wait: Duration,
    buf: &mut [u8],
) -> Result<Option<(SocketAddr, u32)>> {
    let txid = random_bytes::<12>()?;
    let req = build_stun_binding_request(txid);
    let sent_at = Instant::now();
    if relay.send_to(target, &req).await.is_err() {
        return Ok(None);
    }
    let deadline = sent_at + wait;
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Ok(None);
        }
        let Ok(Ok(payload)) = timeout(remaining, relay.recv_payload(buf)).await else {
            return Ok(None);
        };
        if let Some(mapped) = parse_stun_mapped_address(&payload, &txid) {
            let ms = sent_at.elapsed().as_millis().min(u32::MAX as u128) as u32;
            return Ok(Some((mapped, ms)));
        }
    }
}

async fn run_stun_probe(
    relay: &ProbeRelay,
    stun_targets: &[SocketAddr],
    dns_fallback: Option<SocketAddr>,
) -> UdpProbeOutcome {
    let mut buf = vec![0u8; 2048];
    let overall_deadline = Instant::now() + STUN_TOTAL_BUDGET;
    let mut first: Option<(SocketAddr, u32)> = None;

    if let Some(&primary) = stun_targets.first() {
        for _ in 0..2 {
            let remaining = overall_deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                break;
            }
            let wait = remaining.min(STUN_ATTEMPT_TIMEOUT);
            match send_stun_once(relay, primary, wait, &mut buf).await {
                Ok(Some(hit)) => {
                    first = Some(hit);
                    break;
                }
                Ok(None) => {}
                Err(_) => return UdpProbeOutcome::Failed,
            }
        }
    }

    if let Some((mapped1, latency_ms)) = first {
        let full_cone = if let Some(&secondary) = stun_targets.get(1) {
            let remaining = overall_deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                None
            } else {
                let wait = remaining.min(STUN_ATTEMPT_TIMEOUT);
                match send_stun_once(relay, secondary, wait, &mut buf).await {
                    Ok(hit) => hit.map(|(mapped2, _)| mapped1 == mapped2),
                    Err(_) => return UdpProbeOutcome::Failed,
                }
            }
        } else {
            None
        };
        return UdpProbeOutcome::Supported {
            latency_ms,
            full_cone,
        };
    }

    if let Some(&secondary) = stun_targets.get(1) {
        let remaining = overall_deadline.saturating_duration_since(Instant::now());
        let wait = if remaining.is_zero() {
            STUN_ATTEMPT_TIMEOUT
        } else {
            remaining.min(STUN_ATTEMPT_TIMEOUT)
        };
        match send_stun_once(relay, secondary, wait, &mut buf).await {
            Ok(Some((_, latency_ms))) => {
                return UdpProbeOutcome::Supported {
                    latency_ms,
                    full_cone: None,
                };
            }
            Ok(None) => {}
            Err(_) => return UdpProbeOutcome::Failed,
        }
    }

    if let Some(dns_addr) = dns_fallback {
        let Ok(txid_bytes) = random_bytes::<2>() else {
            return UdpProbeOutcome::Failed;
        };
        let txid = u16::from_be_bytes(txid_bytes);
        let query = build_dns_fallback_query(txid);
        let sent_at = Instant::now();
        if relay.send_to(dns_addr, &query).await.is_ok() {
            let deadline = sent_at + DNS_FALLBACK_TIMEOUT;
            loop {
                let remaining = deadline.saturating_duration_since(Instant::now());
                if remaining.is_zero() {
                    break;
                }
                let Ok(Ok(payload)) = timeout(remaining, relay.recv_payload(&mut buf)).await else {
                    break;
                };
                if matches_dns_reply(&payload, txid) {
                    let ms = sent_at.elapsed().as_millis().min(u32::MAX as u128) as u32;
                    return UdpProbeOutcome::Supported {
                        latency_ms: ms,
                        full_cone: None,
                    };
                }
            }
        }
    }

    UdpProbeOutcome::Timeout
}

#[cfg(test)]
mod tests {
    use super::*;
    use proxyfilter_core::ShadowsocksCipher;
    use std::sync::Arc;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    fn build_stun_xor_response(txid: &[u8; 12], mapped: SocketAddr) -> Vec<u8> {
        let mut resp = vec![0u8; 20];
        resp[0..2].copy_from_slice(&STUN_BINDING_SUCCESS.to_be_bytes());
        resp[4..8].copy_from_slice(&STUN_MAGIC_COOKIE.to_be_bytes());
        resp[8..20].copy_from_slice(txid);
        let cookie = STUN_MAGIC_COOKIE.to_be_bytes();
        let xport = mapped.port() ^ (STUN_MAGIC_COOKIE >> 16) as u16;
        match mapped.ip().to_canonical() {
            IpAddr::V4(v4) => {
                let oct = v4.octets();
                resp.extend_from_slice(&STUN_ATTR_XOR_MAPPED_ADDRESS.to_be_bytes());
                resp.extend_from_slice(&8u16.to_be_bytes());
                resp.extend_from_slice(&[0, 0x01]);
                resp.extend_from_slice(&xport.to_be_bytes());
                resp.extend_from_slice(&[
                    oct[0] ^ cookie[0],
                    oct[1] ^ cookie[1],
                    oct[2] ^ cookie[2],
                    oct[3] ^ cookie[3],
                ]);
            }
            IpAddr::V6(v6) => {
                let oct = v6.octets();
                resp.extend_from_slice(&STUN_ATTR_XOR_MAPPED_ADDRESS.to_be_bytes());
                resp.extend_from_slice(&20u16.to_be_bytes());
                resp.extend_from_slice(&[0, 0x02]);
                resp.extend_from_slice(&xport.to_be_bytes());
                for (i, &b) in oct.iter().enumerate() {
                    let mask = if i < 4 { cookie[i] } else { txid[i - 4] };
                    resp.push(b ^ mask);
                }
            }
        }
        let attr_len = (resp.len() - 20) as u16;
        resp[2..4].copy_from_slice(&attr_len.to_be_bytes());
        resp
    }

    async fn mock_stun_server(reply_mapped: SocketAddr) -> SocketAddr {
        let sock = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let addr = sock.local_addr().unwrap();
        tokio::spawn(async move {
            let mut buf = [0u8; 256];
            while let Ok((n, from)) = sock.recv_from(&mut buf).await {
                if n >= 20 {
                    let txid: [u8; 12] = buf[8..20].try_into().unwrap();
                    let resp = build_stun_xor_response(&txid, reply_mapped);
                    let _ = sock.send_to(&resp, from).await;
                }
            }
        });
        addr
    }

    async fn mock_socks5_udp_server(drop_udp: bool, refuse: bool) -> SocketAddr {
        let tcp = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = tcp.local_addr().unwrap();
        tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = tcp.accept().await else {
                    break;
                };
                tokio::spawn(async move {
                    let mut greeting = [0u8; 3];
                    let _ = stream.read_exact(&mut greeting).await;
                    let _ = stream.write_all(&[5, 0]).await;
                    let mut req_head = [0u8; 4];
                    if stream.read_exact(&mut req_head).await.is_err() {
                        return;
                    }
                    let addr_len = match req_head[3] {
                        1 => 4,
                        4 => 16,
                        _ => return,
                    };
                    let mut rest = vec![0u8; addr_len + 2];
                    let _ = stream.read_exact(&mut rest).await;
                    if refuse {
                        let _ = stream.write_all(&[5, 7, 0, 1, 0, 0, 0, 0, 0, 0]).await;
                        return;
                    }
                    let relay = UdpSocket::bind("127.0.0.1:0").await.unwrap();
                    let relay_port = relay.local_addr().unwrap().port();
                    let mut reply = vec![5, 0, 0, 1, 127, 0, 0, 1];
                    reply.extend_from_slice(&relay_port.to_be_bytes());
                    let _ = stream.write_all(&reply).await;
                    tokio::spawn(async move {
                        let outbound = UdpSocket::bind("127.0.0.1:0").await.unwrap();
                        let mut in_buf = [0u8; 2048];
                        let mut out_buf = [0u8; 2048];
                        let mut client_addr: Option<SocketAddr> = None;
                        let mut last_target: Option<SocketAddr> = None;
                        loop {
                            tokio::select! {
                                res = relay.recv_from(&mut in_buf) => {
                                    let Ok((n, from)) = res else { break; };
                                    client_addr = Some(from);
                                    if drop_udp {
                                        continue;
                                    }
                                    if let Some(dgram) = wire::Datagram::parse_raw(&in_buf[..n]) {
                                        if let Ok(dst) = format!("{}:{}", dgram.target.host, dgram.target.port).parse::<SocketAddr>() {
                                            last_target = Some(dst);
                                            let _ = outbound.send_to(dgram.payload, dst).await;
                                        }
                                    }
                                }
                                res = outbound.recv_from(&mut out_buf) => {
                                    let Ok((n, from)) = res else { break; };
                                    if let Some(client) = client_addr {
                                        let src = last_target.unwrap_or(from);
                                        let hdr = wire::header(src);
                                        let mut frame = Vec::with_capacity(hdr.len() + n);
                                        frame.extend_from_slice(&hdr);
                                        frame.extend_from_slice(&out_buf[..n]);
                                        let _ = relay.send_to(&frame, client).await;
                                    }
                                }
                            }
                        }
                    });
                    let mut drain = [0u8; 16];
                    while let Ok(n) = stream.read(&mut drain).await {
                        if n == 0 {
                            break;
                        }
                    }
                });
            }
        });
        addr
    }

    fn socks5_node(addr: SocketAddr, supports_udp: bool) -> ProxyNode {
        ProxyNode {
            id: "n".into(),
            name: "test".into(),
            protocol: ProxyProtocol::Socks5,
            host: addr.ip().to_string(),
            port: addr.port(),
            username: None,
            password: None,
            cipher: None,
            tls_skip_verify: false,
            ipsec_psk: None,
            supports_udp,
            bind_nic_id: None,
            dns: Vec::new(),
            tags: Vec::new(),
            latency_ms: None,
            healthy: false,
        }
    }

    #[tokio::test]
    async fn socks5_stun_probe_detects_full_cone_and_symmetric() {
        let proxy = mock_socks5_udp_server(false, false).await;
        let mapped_a: SocketAddr = "203.0.113.10:40000".parse().unwrap();
        let mapped_b: SocketAddr = "203.0.113.10:40001".parse().unwrap();
        let stun1 = mock_stun_server(mapped_a).await;
        let stun2_same = mock_stun_server(mapped_a).await;
        let stun2_diff = mock_stun_server(mapped_b).await;
        let guard = LoopGuard::new();
        let local: SocketAddr = "127.0.0.1:8765".parse().unwrap();

        let full = probe_node_udp_with_targets(
            &socks5_node(proxy, true),
            local,
            &guard,
            &[stun1, stun2_same],
            None,
        )
        .await;
        assert!(matches!(
            full,
            UdpProbeOutcome::Supported {
                full_cone: Some(true),
                ..
            }
        ));

        let sym = probe_node_udp_with_targets(
            &socks5_node(proxy, true),
            local,
            &guard,
            &[stun1, stun2_diff],
            None,
        )
        .await;
        assert!(matches!(
            sym,
            UdpProbeOutcome::Supported {
                full_cone: Some(false),
                ..
            }
        ));
    }

    #[tokio::test]
    async fn socks5_probe_classifies_refused_timeout_unsupported_and_self_loop() {
        let guard = LoopGuard::new();
        let local: SocketAddr = "127.0.0.1:8765".parse().unwrap();

        let refused_proxy = mock_socks5_udp_server(false, true).await;
        assert_eq!(
            probe_node_udp_with_targets(
                &socks5_node(refused_proxy, true),
                local,
                &guard,
                &[],
                None
            )
            .await,
            UdpProbeOutcome::RelayRefused
        );

        let silent_proxy = mock_socks5_udp_server(true, false).await;
        let stun1 = mock_stun_server("203.0.113.10:40000".parse().unwrap()).await;
        assert_eq!(
            probe_node_udp_with_targets(
                &socks5_node(silent_proxy, true),
                local,
                &guard,
                &[stun1],
                None
            )
            .await,
            UdpProbeOutcome::Timeout
        );

        assert_eq!(
            probe_node_udp_with_targets(
                &socks5_node(refused_proxy, false),
                local,
                &guard,
                &[],
                None
            )
            .await,
            UdpProbeOutcome::Unsupported
        );

        let mut http_node = socks5_node(refused_proxy, true);
        http_node.protocol = ProxyProtocol::Http;
        assert_eq!(
            probe_node_udp_with_targets(&http_node, local, &guard, &[], None).await,
            UdpProbeOutcome::Unsupported
        );

        let mut loop_node = socks5_node(local, true);
        loop_node.port = local.port();
        assert_eq!(
            probe_node_udp_with_targets(&loop_node, local, &guard, &[], None).await,
            UdpProbeOutcome::Failed
        );
    }

    #[tokio::test]
    async fn shadowsocks_stun_probe_reports_supported() {
        let mapped: SocketAddr = "198.51.100.5:50000".parse().unwrap();
        let stun = mock_stun_server(mapped).await;
        let node = ProxyNode {
            id: "ss".into(),
            name: "ss".into(),
            protocol: ProxyProtocol::Shadowsocks,
            host: "127.0.0.1".into(),
            port: 0,
            username: None,
            password: Some("test-pass".into()),
            cipher: Some(ShadowsocksCipher::Aes128Gcm),
            tls_skip_verify: false,
            ipsec_psk: None,
            supports_udp: true,
            bind_nic_id: None,
            dns: Vec::new(),
            tags: Vec::new(),
            latency_ms: None,
            healthy: false,
        };
        let session = Arc::new(shadowsocks::UdpSession::from_node(&node).unwrap());
        let server_sock = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let server_addr = server_sock.local_addr().unwrap();
        let server_session = Arc::clone(&session);
        tokio::spawn(async move {
            let outbound = UdpSocket::bind("127.0.0.1:0").await.unwrap();
            let mut in_buf = [0u8; 2048];
            let mut out_buf = [0u8; 2048];
            let mut client: Option<SocketAddr> = None;
            loop {
                tokio::select! {
                    res = server_sock.recv_from(&mut in_buf) => {
                        let Ok((n, from)) = res else { break; };
                        client = Some(from);
                        if let Some(((host, port), payload)) = server_session.open(&in_buf[..n]) {
                            if let Ok(dst) = format!("{host}:{port}").parse::<SocketAddr>() {
                                let _ = outbound.send_to(&payload, dst).await;
                            }
                        }
                    }
                    res = outbound.recv_from(&mut out_buf) => {
                        let Ok((n, from)) = res else { break; };
                        if let Some(c) = client {
                            if let Ok(sealed) = server_session.seal(&from.ip().to_string(), from.port(), &out_buf[..n]) {
                                let _ = server_sock.send_to(&sealed, c).await;
                            }
                        }
                    }
                }
            }
        });
        let mut ss_node = node;
        ss_node.port = server_addr.port();
        let guard = LoopGuard::new();
        let res = probe_node_udp_with_targets(
            &ss_node,
            "127.0.0.1:8765".parse().unwrap(),
            &guard,
            &[stun, stun],
            None,
        )
        .await;
        assert!(matches!(
            res,
            UdpProbeOutcome::Supported {
                full_cone: Some(true),
                ..
            }
        ));
    }

    #[test]
    fn stun_parser_handles_ipv6_xor_mapped_and_rejects_bad_txid() {
        let txid = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12];
        let v6: SocketAddr = "[2001:db8::42]:34780".parse().unwrap();
        let pkt = build_stun_xor_response(&txid, v6);
        assert_eq!(parse_stun_mapped_address(&pkt, &txid), Some(v6));
        let wrong = [9u8; 12];
        assert_eq!(parse_stun_mapped_address(&pkt, &wrong), None);
    }
}
