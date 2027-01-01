//! Ping through the tunnel. The tunnel's routes take every ICMP echo request,
//! and neither SOCKS nor Shadowsocks can carry one, so a destination the
//! rules send direct is pinged from this machine, past the tunnel, and its
//! real answer is handed back. Proxied and blocked destinations stay silent:
//! answering them here would claim a reachability nobody measured, and
//! pinging them direct would show them this machine's address.

use super::device::{OutboundGuard, TunConfig, Waker};
use super::stack::{
    internet_checksum, preview_flow_target, skip_ipv6_ext_headers, unspecified_peer,
};
use crate::EngineContext;
use proxyfilter_core::{RuleAction, TransportProtocol};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{mpsc, Semaphore};

const TIMEOUT: Duration = Duration::from_secs(4);
/// Pings in flight at once; further requests are dropped.
const MAX_IN_FLIGHT: usize = 32;
/// Echo data larger than this is not forwarded.
const MAX_DATA: usize = 8192;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Echo {
    pub src: IpAddr,
    pub dst: IpAddr,
    pub id: u16,
    pub seq: u16,
    pub data: Vec<u8>,
}

/// An ICMP or ICMPv6 echo request, or `None` for any other packet.
pub(crate) fn parse_echo_request(pkt: &[u8]) -> Option<Echo> {
    let (src, dst, body, kind): (IpAddr, IpAddr, &[u8], u8) = match pkt.first()? >> 4 {
        4 => {
            let ihl = usize::from(pkt[0] & 0x0f) * 4;
            let total = usize::from(u16::from_be_bytes([*pkt.get(2)?, *pkt.get(3)?]));
            if ihl < 20 || total > pkt.len() || total < ihl + 8 || pkt.len() < 20 {
                return None;
            }
            // Fragments are reassembled before this is reached.
            if u16::from_be_bytes([pkt[6], pkt[7]]) & 0x3fff != 0 || pkt[9] != 1 {
                return None;
            }
            let address = |at: usize| Ipv4Addr::new(pkt[at], pkt[at + 1], pkt[at + 2], pkt[at + 3]);
            (address(12).into(), address(16).into(), &pkt[ihl..total], 8)
        }
        6 => {
            if pkt.len() < 40 {
                return None;
            }
            let len = usize::from(u16::from_be_bytes([pkt[4], pkt[5]]));
            let (proto, body) = skip_ipv6_ext_headers(pkt[6], pkt.get(40..40 + len)?)?;
            if proto != 58 {
                return None;
            }
            let address = |at: usize| {
                let mut octets = [0u8; 16];
                octets.copy_from_slice(&pkt[at..at + 16]);
                Ipv6Addr::from(octets)
            };
            (address(8).into(), address(24).into(), body, 128)
        }
        _ => return None,
    };
    if body.len() < 8 || body.len() > MAX_DATA + 8 || body[0] != kind || body[1] != 0 {
        return None;
    }
    Some(Echo {
        src,
        dst,
        id: u16::from_be_bytes([body[4], body[5]]),
        seq: u16::from_be_bytes([body[6], body[7]]),
        data: body[8..].to_vec(),
    })
}

/// The echo reply the application expects: from the address it pinged.
pub(crate) fn echo_reply(echo: &Echo) -> Option<Vec<u8>> {
    let icmp = |kind: u8| {
        let mut body = vec![kind, 0, 0, 0];
        body.extend_from_slice(&echo.id.to_be_bytes());
        body.extend_from_slice(&echo.seq.to_be_bytes());
        body.extend_from_slice(&echo.data);
        body
    };
    match (echo.dst, echo.src) {
        (IpAddr::V4(from), IpAddr::V4(to)) => {
            let mut body = icmp(0);
            let sum = internet_checksum(0, &body);
            body[2..4].copy_from_slice(&sum.to_be_bytes());
            let total = u16::try_from(20 + body.len()).ok()?;
            let mut pkt = vec![0u8; 20];
            pkt[0] = 0x45;
            pkt[2..4].copy_from_slice(&total.to_be_bytes());
            pkt[8] = 64;
            pkt[9] = 1;
            pkt[12..16].copy_from_slice(&from.octets());
            pkt[16..20].copy_from_slice(&to.octets());
            let sum = internet_checksum(0, &pkt);
            pkt[10..12].copy_from_slice(&sum.to_be_bytes());
            pkt.extend_from_slice(&body);
            Some(pkt)
        }
        (IpAddr::V6(from), IpAddr::V6(to)) => {
            let mut body = icmp(129);
            let len = u16::try_from(body.len()).ok()?;
            let pseudo = from
                .segments()
                .into_iter()
                .chain(to.segments())
                .map(u32::from)
                .sum::<u32>()
                + 58
                + u32::from(len);
            let sum = internet_checksum(pseudo, &body);
            body[2..4].copy_from_slice(&sum.to_be_bytes());
            let mut pkt = vec![0u8; 40];
            pkt[0] = 0x60;
            pkt[4..6].copy_from_slice(&len.to_be_bytes());
            pkt[6] = 58;
            pkt[7] = 64;
            pkt[8..24].copy_from_slice(&from.octets());
            pkt[24..40].copy_from_slice(&to.octets());
            pkt.extend_from_slice(&body);
            Some(pkt)
        }
        _ => None,
    }
}

/// Where a ping may go, by the rules.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Target {
    /// Ping this address from this machine.
    Address(IpAddr),
    /// A FakeIP destination the rules send direct: resolve, then ping.
    Name(String),
    Silent,
}

/// The rules have no ICMP; they are asked about a TCP flow with no port, so
/// rules that name a port do not match.
pub(crate) fn target(ctx: &Arc<EngineContext>, dst: IpAddr) -> Target {
    let service = crate::dns::current();
    let domain = match crate::dns::restore(service.as_deref(), dst) {
        crate::dns::FakeLookup::Domain(domain) => Some(domain),
        crate::dns::FakeLookup::Unmapped => return Target::Silent,
        crate::dns::FakeLookup::NotFake => None,
    };
    let peer = SocketAddr::new(dst, 0);
    let eval = if domain.is_some() {
        unspecified_peer(peer)
    } else {
        peer
    };
    let dns = ctx.dns_cfg.load_full();
    let outcome = preview_flow_target(
        &dns,
        &ctx.rules.snapshot(),
        &ctx.loop_guard,
        (0, "", ""),
        domain.as_deref(),
        eval,
        TransportProtocol::Tcp,
    );
    match (outcome.action, domain) {
        (RuleAction::Direct | RuleAction::DirectNic(_), Some(name)) => Target::Name(name),
        (RuleAction::Direct | RuleAction::DirectNic(_), None) => Target::Address(dst),
        _ => Target::Silent,
    }
}

/// Answers the tunnel's echo requests.
pub(crate) struct Pinger {
    /// Only this machine's requests are answered; they leave from the
    /// adapter's own address. A ping of ours that came back into the tunnel
    /// would carry the physical one, and is dropped instead of looping.
    v4: Ipv4Addr,
    v6: Option<Ipv6Addr>,
    guard: OutboundGuard,
    slots: Arc<Semaphore>,
}

impl Pinger {
    pub(crate) fn new(cfg: &TunConfig) -> Self {
        Self {
            v4: cfg.ipv4_addr,
            v6: cfg.ipv6_enabled.then_some(cfg.ipv6_addr),
            guard: cfg.outbound_guard,
            slots: Arc::new(Semaphore::new(MAX_IN_FLIGHT)),
        }
    }

    /// Whether `pkt` was an echo request; its reply, if any, arrives on
    /// `replies` later.
    pub(crate) fn take(
        &self,
        pkt: &[u8],
        ctx: &Arc<EngineContext>,
        rt: &tokio::runtime::Handle,
        replies: &mpsc::Sender<Vec<u8>>,
        wake: &Waker,
    ) -> bool {
        let Some(echo) = parse_echo_request(pkt) else {
            return false;
        };
        let ours = match echo.src {
            IpAddr::V4(src) => src == self.v4,
            IpAddr::V6(src) => Some(src) == self.v6,
        };
        if !ours || echo.dst.is_multicast() || echo.dst.is_unspecified() {
            return true;
        }
        let target = target(ctx, echo.dst);
        if target == Target::Silent {
            return true;
        }
        let Ok(slot) = Arc::clone(&self.slots).try_acquire_owned() else {
            return true;
        };
        let (guard, replies, wake) = (self.guard, replies.clone(), Arc::clone(wake));
        rt.spawn(async move {
            let address = match target {
                Target::Address(ip) => Some(ip),
                Target::Name(name) => {
                    crate::dns::resolve_direct(&name, 0)
                        .await
                        .ok()
                        .and_then(|found| {
                            found
                                .into_iter()
                                .map(|a| a.ip())
                                .find(|ip| ip.is_ipv4() == echo.dst.is_ipv4())
                        })
                }
                Target::Silent => None,
            };
            let Some(address) = address else { return };
            let data = echo.data.clone();
            let answered =
                tokio::task::spawn_blocking(move || send::ping(address, &data, guard, TIMEOUT))
                    .await
                    .unwrap_or(false);
            drop(slot);
            if let Some(pkt) = answered.then(|| echo_reply(&echo)).flatten() {
                if replies.send(pkt).await.is_ok() {
                    wake();
                }
            }
        });
        true
    }
}

/// One echo request and its reply, blocking the calling thread.
#[cfg(unix)]
mod send {
    use super::*;
    use socket2::{Domain, Protocol, Socket, Type};
    use std::mem::MaybeUninit;
    use std::time::Instant;

    pub(super) fn ping(to: IpAddr, data: &[u8], guard: OutboundGuard, timeout: Duration) -> bool {
        try_ping(to, data, guard, timeout).unwrap_or(false)
    }

    pub(super) fn try_ping(
        to: IpAddr,
        data: &[u8],
        guard: OutboundGuard,
        timeout: Duration,
    ) -> std::io::Result<bool> {
        let v4 = to.is_ipv4();
        let (domain, protocol) = if v4 {
            (Domain::IPV4, Protocol::ICMPV4)
        } else {
            (Domain::IPV6, Protocol::ICMPV6)
        };
        // The tunnel already needs the rights a raw socket needs.
        let socket = Socket::new(domain, Type::RAW, Some(protocol))?;
        guard.protect(&socket, SocketAddr::new(to, 0))?;
        socket.connect(&SocketAddr::new(to, 0).into())?;
        let id = u16::from_be_bytes([rand_byte(), rand_byte()]);
        let mut request = vec![if v4 { 8 } else { 128 }, 0, 0, 0];
        request.extend_from_slice(&id.to_be_bytes());
        request.extend_from_slice(&1u16.to_be_bytes());
        request.extend_from_slice(data);
        if v4 {
            // The kernel fills in the ICMPv6 checksum itself.
            let sum = internet_checksum(0, &request);
            request[2..4].copy_from_slice(&sum.to_be_bytes());
        }
        socket.send(&request)?;
        let deadline = Instant::now() + timeout;
        let mut buf = vec![MaybeUninit::<u8>::new(0); MAX_DATA + 128];
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Ok(false);
            }
            socket.set_read_timeout(Some(left))?;
            let n = socket.recv(&mut buf)?;
            // SAFETY: every byte was initialised above, and `recv` only writes.
            let got = unsafe { std::slice::from_raw_parts(buf.as_ptr().cast::<u8>(), n) };
            // IPv4 raw sockets hand over the IP header too.
            let body = match got.first() {
                Some(first) if v4 => got.get(usize::from(first & 0x0f) * 4..).unwrap_or(&[]),
                _ => got,
            };
            if body.len() >= 8
                && body[0] == if v4 { 0 } else { 129 }
                && body[4..6] == id.to_be_bytes()
            {
                return Ok(true);
            }
        }
    }

    fn rand_byte() -> u8 {
        use ring::rand::{SecureRandom, SystemRandom};
        let mut byte = [0u8; 1];
        let _ = SystemRandom::new().fill(&mut byte);
        byte[0]
    }
}

/// Windows sends echoes without a raw socket. Giving the physical adapter's
/// address as the source keeps the request out of the tunnel.
#[cfg(windows)]
mod send {
    use super::*;
    use windows::Win32::NetworkManagement::IpHelper::{
        Icmp6CreateFile, Icmp6SendEcho2, IcmpCloseHandle, IcmpCreateFile, IcmpSendEcho2Ex,
        ICMPV6_ECHO_REPLY_LH, ICMP_ECHO_REPLY,
    };

    const IP_SUCCESS: u32 = 0;

    /// The source an echo leaves from: the physical adapter's address, or
    /// `unspecified` where the system sends past the tunnel by itself (LAN,
    /// static routes). Anything else would come back into the tunnel.
    fn echo_source<T>(pinned: Option<T>, past_tunnel: bool, unspecified: T) -> Option<T> {
        pinned.or_else(|| past_tunnel.then_some(unspecified))
    }

    pub(super) fn ping(to: IpAddr, data: &[u8], guard: OutboundGuard, timeout: Duration) -> bool {
        let source = guard.preferred_bind_ip(SocketAddr::new(to, 0));
        let past_tunnel = matches!(guard, OutboundGuard::None) || guard.routed_around_tunnel(to);
        let millis = u32::try_from(timeout.as_millis()).unwrap_or(u32::MAX);
        let Ok(size) = u16::try_from(data.len()) else {
            return false;
        };
        // Room for the reply header, the echoed data and an ICMP error.
        let mut reply = vec![0u64; (data.len() + 256) / 8 + 1];
        let room = (reply.len() * 8) as u32;
        match to {
            IpAddr::V4(to) => {
                let pinned = match source {
                    Some(IpAddr::V4(from)) => Some(from),
                    _ => None,
                };
                let Some(from) = echo_source(pinned, past_tunnel, Ipv4Addr::UNSPECIFIED) else {
                    return false;
                };
                // SAFETY: the buffers outlive this synchronous call, and the
                // handle is closed after it.
                unsafe {
                    let Ok(handle) = IcmpCreateFile() else {
                        return false;
                    };
                    let count = IcmpSendEcho2Ex(
                        handle,
                        None,
                        None,
                        None,
                        u32::from_ne_bytes(from.octets()),
                        u32::from_ne_bytes(to.octets()),
                        data.as_ptr().cast(),
                        size,
                        None,
                        reply.as_mut_ptr().cast(),
                        room,
                        millis,
                    );
                    let _ = IcmpCloseHandle(handle);
                    count > 0 && (*reply.as_ptr().cast::<ICMP_ECHO_REPLY>()).Status == IP_SUCCESS
                }
            }
            IpAddr::V6(to) => {
                let pinned = match source {
                    Some(IpAddr::V6(from)) => Some(from),
                    _ => None,
                };
                let Some(from) = echo_source(pinned, past_tunnel, Ipv6Addr::UNSPECIFIED) else {
                    return false;
                };
                let from = super::super::windows_wintun::sockaddr_v6(from);
                let to = super::super::windows_wintun::sockaddr_v6(to);
                // SAFETY: as above.
                unsafe {
                    let Ok(handle) = Icmp6CreateFile() else {
                        return false;
                    };
                    let count = Icmp6SendEcho2(
                        handle,
                        None,
                        None,
                        None,
                        &from.Ipv6,
                        &to.Ipv6,
                        data.as_ptr().cast(),
                        size,
                        None,
                        reply.as_mut_ptr().cast(),
                        room,
                        millis,
                    );
                    let _ = IcmpCloseHandle(handle);
                    count > 0
                        && (*reply.as_ptr().cast::<ICMPV6_ECHO_REPLY_LH>()).Status == IP_SUCCESS
                }
            }
        }
    }

    #[cfg(test)]
    mod source_tests {
        use super::*;

        #[test]
        fn an_echo_without_the_adapters_address_only_goes_past_the_tunnel() {
            let unset = Ipv4Addr::UNSPECIFIED;
            let adapter = Ipv4Addr::new(192, 0, 2, 1);
            assert_eq!(echo_source(Some(adapter), false, unset), Some(adapter));
            assert_eq!(echo_source(None, true, unset), Some(unset));
            assert_eq!(echo_source(None, false, unset), None);
        }
    }
}

#[cfg(not(any(unix, windows)))]
mod send {
    use super::*;

    pub(super) fn ping(_: IpAddr, _: &[u8], _: OutboundGuard, _: Duration) -> bool {
        false
    }
}

#[cfg(test)]
#[path = "icmp_tests.rs"]
mod tests;
