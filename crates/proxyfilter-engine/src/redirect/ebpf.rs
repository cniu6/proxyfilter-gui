//! Linux eBPF connect hooks: per-app redirect with no firewall rules, no
//! routes and nothing loaded into the apps.
//!
//! Hooks on the cgroup v2 root see every `connect`, `sendmsg`, `recvmsg` and
//! `getpeername` in our network namespace. For an app socket headed off-host,
//! the connect or sendmsg hook picks a slot, records the original destination
//! and the calling process in the slot map, and points the socket at
//! 127.a.b.c on our loopback port, where a.b.c is the slot. Our listeners read
//! the slot back from the local address of each connection or datagram. The
//! recvmsg and getpeername hooks show the original address to the app again.
//!
//! The hooks are attached through bpf links held only by this process, so the
//! kernel detaches them on stop and also if the process dies.

mod asm;
mod progs;
mod slot;
mod sys;

pub(crate) use sys::missing_kernel;

use super::{cmd, Active};
use crate::os_compat::cgroup2_root;
use crate::transparent::linux_sock;
use crate::transparent::runner::{self, Runner};
use crate::transparent::serve::{tcp_accept_loop, tcp_accept_loop_blocking};
use crate::transparent::udp::{ReturnPath, ReturnSink, UdpHub};
use crate::transparent::{Intercepted, Relay};
use crate::tun::device::OutboundGuard;
use crate::EngineContext;
use anyhow::{Context, Result};
use arc_swap::ArcSwap;
use proxyfilter_core::EngineMode;
use slot::{identify, identify_v6, VALUE_SIZE};
#[cfg(test)]
use slot::{slot_of, v6_cookie_key, Slot};
use std::io;
use std::net::{IpAddr, SocketAddr, UdpSocket};
use std::os::fd::{AsRawFd, OwnedFd};
use std::sync::Arc;
use tokio::io::Interest;
use tokio::sync::watch;

const RELAY: Relay = Relay {
    mode: EngineMode::EbpfRedirect,
    unknown_name: "ebpf-client",
    // Our own process is skipped by the hooks; no socket mark is needed.
    guard: OutboundGuard::None,
};
const SLOTS: u32 = 65_536;

// cgroup attach types from the uapi header.
const CONNECT4: u32 = 10;
const CONNECT6: u32 = 11;
const SENDMSG4: u32 = 14;
const SENDMSG6: u32 = 15;
const RECVMSG4: u32 = 19;
const RECVMSG6: u32 = 20;
const GETPEERNAME4: u32 = 29;
const GETPEERNAME6: u32 = 30;

/// Local route that makes every IPv6 slot address (`fd70:6672:6f78::7fab:cdef`)
/// belong to `lo`. Setting `src ::1` prevents RFC 6724 from picking a non-loopback
/// ULA/global source address that would mismatch `SO_BINDTODEVICE("lo")`.
const SLOT6_ROUTE: &str = "fd70:6672:6f78::7f00:0/104";

struct SlotRoute {
    guard: Option<crate::kill_guard::Guard>,
}

impl SlotRoute {
    fn install() -> Result<Self> {
        cmd::run(
            "ip",
            &[
                "-6",
                "route",
                "replace",
                "local",
                SLOT6_ROUTE,
                "dev",
                "lo",
                "src",
                "::1",
                "table",
                "local",
            ],
        )?;
        let guard = crate::os_compat::find_in_path("ip").and_then(|ip| {
            let undo = [(
                ip.as_path(),
                vec![
                    "-6".to_owned(),
                    "route".to_owned(),
                    "del".to_owned(),
                    "local".to_owned(),
                    SLOT6_ROUTE.to_owned(),
                    "dev".to_owned(),
                    "lo".to_owned(),
                    "table".to_owned(),
                    "local".to_owned(),
                ],
            )];
            crate::kill_guard::Guard::arm(&undo)
        });
        if guard.is_none() {
            tracing::warn!("eBPF IPv6 slot route stays until cleanup if this process is killed");
        }
        Ok(Self { guard })
    }
}

impl Drop for SlotRoute {
    fn drop(&mut self) {
        let _ = cmd::run(
            "ip",
            &[
                "-6",
                "route",
                "del",
                "local",
                SLOT6_ROUTE,
                "dev",
                "lo",
                "table",
                "local",
            ],
        );
        if let Some(guard) = self.guard.take() {
            guard.disarm();
        }
    }
}

fn ipv6_slots(
    tcp_port: u16,
    udp_port: u16,
) -> Option<(std::net::TcpListener, UdpSocket, SlotRoute)> {
    if !host_has_ipv6() {
        return None;
    }
    let tcp = linux_sock::device_tcp_listener_v6(tcp_port, "lo").ok()?;
    let udp = linux_sock::pktinfo_listener_v6(udp_port, "lo").ok()?;
    tcp.set_nonblocking(true).ok()?;
    let route = SlotRoute::install().ok()?;
    Some((tcp, udp, route))
}

struct Running {
    runner: Runner,
    /// Dropping these detaches the hooks; they go before the listeners close.
    links: Vec<OwnedFd>,
    /// Removed last, after hooks detach and listeners stop.
    route: Option<SlotRoute>,
}

fn is_ipv6_unavailable(err: &io::Error) -> bool {
    matches!(
        err.raw_os_error(),
        Some(libc::EAFNOSUPPORT | libc::EADDRNOTAVAIL | libc::EPROTONOSUPPORT)
    )
}

fn host_has_ipv6() -> bool {
    std::path::Path::new("/proc/sys/net/ipv6").exists()
}

fn is_v6_hook(attach: u32) -> bool {
    matches!(attach, CONNECT6 | SENDMSG6 | RECVMSG6 | GETPEERNAME6)
}

fn load_programs(params: &progs::Params) -> Result<Vec<(OwnedFd, u32, bool)>> {
    let required = [
        (progs::rewrite(params, false, false), CONNECT4),
        (progs::rewrite(params, true, false), CONNECT6),
        (progs::rewrite(params, false, true), SENDMSG4),
        (progs::rewrite(params, true, true), SENDMSG6),
        (progs::restore(params, false), RECVMSG4),
        (progs::restore(params, true), RECVMSG6),
    ];
    let optional = [
        (progs::restore(params, false), GETPEERNAME4),
        (progs::restore(params, true), GETPEERNAME6),
    ];
    // A kernel booted with `ipv6.disable=1` refuses the IPv6 hook types
    // (EINVAL). There is no IPv6 traffic to catch, so the IPv4 hooks suffice.
    let ipv6 = host_has_ipv6();
    let mut loaded = Vec::new();
    for (insns, attach) in &required {
        match sys::load(insns, *attach) {
            Ok(fd) => loaded.push((fd, *attach, true)),
            Err(_) if !ipv6 && is_v6_hook(*attach) => {}
            Err(err) => return Err(err.context(format!("无法加载 eBPF 程序（挂载点 {attach}）"))),
        }
    }
    for (insns, attach) in &optional {
        if let Ok(fd) = sys::load(insns, *attach) {
            loaded.push((fd, *attach, false));
        }
    }
    Ok(loaded)
}

pub(crate) fn start(ctx: Arc<EngineContext>) -> Result<Box<dyn Active>> {
    let root = cgroup2_root().context("找不到 cgroup v2 挂载点，eBPF 钩子需要 cgroup v2")?;
    let cgroup: OwnedFd = std::fs::File::open(&root)
        .with_context(|| format!("无法打开 {}", root.display()))?
        .into();
    let netns =
        sys::netns_cookie().context("无法读取网络命名空间标识（需要 Linux 5.14 或更新）")?;
    let tcp = linux_sock::device_tcp_listener(0, "lo").context("无法在 lo 上监听（需要 root）")?;
    let udp = linux_sock::pktinfo_listener(0, "lo").context("无法在 lo 上创建 UDP 套接字")?;
    tcp.set_nonblocking(true)?;
    let (tcp_port, udp_port) = (tcp.local_addr()?.port(), udp.local_addr()?.port());
    // Prefer the `/104` local IPv6 slot route (`src ::1`): unlimited concurrent
    // IPv6 destinations per unconnected UDP socket and no `udp_diag` lookups.
    // Fall back to the zero-route 4-stripe `[::1]` cookie path if unavailable.
    let (slot6_v6, route) = match ipv6_slots(tcp_port, udp_port) {
        Some((t6, u6, r)) => (Some((t6, u6)), Some(r)),
        None => (None, None),
    };
    let v6_slots = slot6_v6.is_some();
    let mut tcp6 = None;
    let mut udp6 = Vec::new();
    let mut udp6_ports = [0u16; progs::UDP6_PORTS];
    if !v6_slots {
        tcp6 = match linux_sock::v6_only_tcp_listener(0) {
            Ok(s) => {
                s.set_nonblocking(true)?;
                Some(s)
            }
            Err(err) if is_ipv6_unavailable(&err) => None,
            Err(err) => return Err(err).context("无法在 [::1] 上创建 IPv6 TCP 监听套接字"),
        };
        if tcp6.is_some() {
            let mut bound = Vec::with_capacity(progs::UDP6_PORTS);
            for _ in 0..progs::UDP6_PORTS {
                match linux_sock::v6_only_udp_listener(0) {
                    Ok(s) => bound.push(s),
                    Err(err) if is_ipv6_unavailable(&err) && bound.is_empty() => break,
                    Err(err) => return Err(err).context("无法在 [::1] 上创建 IPv6 UDP 监听套接字"),
                }
            }
            if bound.len() == progs::UDP6_PORTS {
                if !linux_sock::udp6_diag_available() {
                    anyhow::bail!("原生 IPv6 UDP 重定向需要内核 NETLINK_SOCK_DIAG（udp_diag）");
                }
                for (idx, sock) in bound.iter().enumerate() {
                    udp6_ports[idx] = sock.local_addr()?.port();
                }
                udp6 = bound;
            } else {
                ctx.telemetry.mem_logs().push(
                    proxyfilter_core::MemLogLevel::Warn,
                    proxyfilter_core::MemLogCategory::Engine,
                    "ebpf-redirect",
                    "Fallback [::1] IPv6 UDP listeners unavailable; native IPv6 UDP will bypass hooks",
                );
            }
        }
    }
    let tcp6_port = tcp6
        .as_ref()
        .map(|s| s.local_addr().map(|a| a.port()))
        .transpose()?
        .unwrap_or(0);
    let map = Arc::new(
        sys::create_map(VALUE_SIZE as u32, SLOTS)
            .context("无法创建 eBPF map（需要 root 或 CAP_BPF）")?,
    );
    let map6 = if v6_slots {
        None
    } else {
        Some(Arc::new(
            sys::create_map_sized(8, VALUE_SIZE as u32, SLOTS)
                .context("无法创建 IPv6 eBPF map（需要 root 或 CAP_BPF）")?,
        ))
    };
    let (pidns_dev, pidns_ino) = sys::nested_pidns().unwrap_or((0, 0));
    let params = progs::Params {
        map_fd: map.as_raw_fd(),
        map6_fd: map6.as_ref().map_or(-1, |m| m.as_raw_fd()),
        pidns_dev,
        pidns_ino,
        own_tgid: std::process::id(),
        netns,
        tcp_port,
        udp_port,
        tcp6_port,
        udp6_ports,
        v6_slots,
    };
    // Load everything before attaching anything, so a refusal changes nothing.
    // In a container on Linux < 6.10 the kernel refuses the helper that
    // translates process ids. Never load the untranslated variant there: it
    // would compare ids of different namespaces, both for our own sockets and
    // for the app behind a connection.
    let loaded = load_programs(&params).map_err(|err| {
        if params.pidns_ino != 0 {
            err.context(
                "eBPF hooks inside a container need Linux 6.10 or later (bpf_get_ns_current_pid_tgid)",
            )
        } else {
            err
        }
    })?;

    let serve_map = Arc::clone(&map);
    let serve_map6 = map6.clone();
    let runner = Runner::spawn("ebpf-redirect", ctx, move |ctx, stop, ready| async move {
        let result = serve(
            tcp,
            slot6_v6,
            tcp6,
            udp,
            udp6,
            serve_map,
            serve_map6,
            ctx,
            stop.clone(),
        );
        let ok = result.is_ok();
        let _ = ready.send(result);
        if ok {
            let mut stop = stop;
            runner::stopped(&mut stop).await;
        }
    })?;
    let mut links = Vec::new();
    for (prog, attach, required) in &loaded {
        match sys::link(prog, &cgroup, *attach) {
            Ok(link) => links.push(link),
            Err(_) if !required => {}
            Err(err) => {
                drop(links);
                let _ = runner.stop();
                drop(route);
                return Err(anyhow::Error::new(err).context(format!(
                    "无法把 eBPF 钩子挂到 {}（挂载点 {attach}）",
                    root.display()
                )));
            }
        }
    }
    Ok(Box::new(Running {
        runner,
        links,
        route,
    }))
}

#[allow(clippy::too_many_arguments)]
fn serve(
    tcp: std::net::TcpListener,
    slot6_v6: Option<(std::net::TcpListener, UdpSocket)>,
    tcp6: Option<std::net::TcpListener>,
    udp: UdpSocket,
    udp6: Vec<UdpSocket>,
    map: Arc<OwnedFd>,
    map6: Option<Arc<OwnedFd>>,
    ctx: Arc<ArcSwap<EngineContext>>,
    stop: watch::Receiver<bool>,
) -> Result<()> {
    let tcp = tokio::net::TcpListener::from_std(tcp)?;
    let tcp_map = Arc::clone(&map);
    tokio::spawn(tcp_accept_loop(
        tcp,
        Arc::clone(&ctx),
        RELAY,
        stop.clone(),
        move |sock, peer| {
            identify(
                &tcp_map,
                peer,
                sock.local_addr().ok()?,
                libc::IPPROTO_TCP as u32,
            )
        },
    ));
    if let Some((slot_tcp6, slot_udp6)) = slot6_v6 {
        let slot_tcp6 = tokio::net::TcpListener::from_std(slot_tcp6)?;
        let slot_tcp_map = Arc::clone(&map);
        tokio::spawn(tcp_accept_loop(
            slot_tcp6,
            Arc::clone(&ctx),
            RELAY,
            stop.clone(),
            move |sock, peer| {
                identify(
                    &slot_tcp_map,
                    peer,
                    sock.local_addr().ok()?,
                    libc::IPPROTO_TCP as u32,
                )
            },
        ));
        let slot_udp6 = Arc::new(tokio::net::UdpSocket::from_std(slot_udp6)?);
        tokio::spawn(udp_loop(
            slot_udp6,
            Arc::clone(&map),
            Arc::clone(&ctx),
            stop.clone(),
        ));
    }
    if let (Some(tcp6), Some(map6_ref)) = (tcp6, map6.as_ref()) {
        let tcp6 = tokio::net::TcpListener::from_std(tcp6)?;
        let tcp6_map = Arc::clone(map6_ref);
        tokio::spawn(tcp_accept_loop_blocking(
            tcp6,
            Arc::clone(&ctx),
            RELAY,
            stop.clone(),
            move |local, peer| {
                let local = local?;
                let (SocketAddr::V6(peer6), SocketAddr::V6(local6)) = (peer, local) else {
                    return None;
                };
                let cookie = linux_sock::socket_cookie_v6(peer6, local6, libc::IPPROTO_TCP)?;
                identify_v6(&tcp6_map, cookie, peer, local, libc::IPPROTO_TCP as u32)
            },
        ));
    }
    let udp = Arc::new(tokio::net::UdpSocket::from_std(udp)?);
    tokio::spawn(udp_loop(udp, map, Arc::clone(&ctx), stop.clone()));
    if let Some(map6_ref) = map6 {
        for sock6 in udp6 {
            let sock6 = Arc::new(tokio::net::UdpSocket::from_std(sock6)?);
            tokio::spawn(udp6_loop(
                sock6,
                Arc::clone(&map6_ref),
                Arc::clone(&ctx),
                stop.clone(),
            ));
        }
    }
    Ok(())
}

async fn udp_loop(
    sock: Arc<tokio::net::UdpSocket>,
    map: Arc<OwnedFd>,
    ctx: Arc<ArcSwap<EngineContext>>,
    mut stop: watch::Receiver<bool>,
) {
    let port = sock.local_addr().map(|a| a.port()).unwrap_or(0);
    let mut hub = UdpHub::new(RELAY, Arc::new(FromSlot(Arc::clone(&sock))));
    let rt = tokio::runtime::Handle::current();
    let mut buf = vec![0u8; 65_535];
    loop {
        tokio::select! {
            _ = runner::stopped(&mut stop) => return,
            ready = sock.readable() => if ready.is_err() { return },
        }
        let fd = sock.as_raw_fd();
        while let Ok(got) = sock.try_io(Interest::READABLE, || linux_sock::recv(fd, &mut buf)) {
            let Some(local_ip) = got.local_ip else {
                continue;
            };
            let local = SocketAddr::new(local_ip, port);
            let Some(flow) = identify(&map, got.src, local, libc::IPPROTO_UDP as u32) else {
                continue;
            };
            hub.dispatch(&ctx.load_full(), flow, buf[..got.len].to_vec(), &rt);
        }
    }
}

/// Replies leave from the slot address the app sent to; the recvmsg hook
/// then shows the app its original destination as the sender.
struct FromSlot(Arc<tokio::net::UdpSocket>);

struct SlotSink {
    sock: Arc<tokio::net::UdpSocket>,
    from: IpAddr,
    to: SocketAddr,
}

impl ReturnPath for FromSlot {
    fn open(&self, flow: &Intercepted) -> io::Result<Box<dyn ReturnSink>> {
        let Some(local) = flow.local else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "no slot address",
            ));
        };
        Ok(Box::new(SlotSink {
            sock: Arc::clone(&self.0),
            from: local.ip(),
            to: flow.src,
        }))
    }
}

impl ReturnSink for SlotSink {
    fn send(&mut self, payload: &[u8]) -> io::Result<()> {
        linux_sock::send_from(self.sock.as_raw_fd(), payload, self.to, self.from).map(|_| ())
    }
}

async fn udp6_loop(
    sock: Arc<tokio::net::UdpSocket>,
    map6: Arc<OwnedFd>,
    ctx: Arc<ArcSwap<EngineContext>>,
    mut stop: watch::Receiver<bool>,
) {
    const UDP6_BATCH_MAX: usize = 64;
    let Ok(local @ SocketAddr::V6(local6)) = sock.local_addr() else {
        return;
    };
    let mut hub = UdpHub::new(RELAY, Arc::new(FromV6Socket(Arc::clone(&sock))));
    let rt = tokio::runtime::Handle::current();
    let mut buf = vec![0u8; 65_535];
    let mut batch: Vec<(std::net::SocketAddrV6, Vec<u8>)> = Vec::with_capacity(UDP6_BATCH_MAX);
    let mut unique_peers: Vec<std::net::SocketAddrV6> = Vec::with_capacity(16);
    loop {
        tokio::select! {
            _ = runner::stopped(&mut stop) => return,
            ready = sock.readable() => if ready.is_err() { return },
        }
        batch.clear();
        unique_peers.clear();
        while batch.len() < UDP6_BATCH_MAX {
            match sock.try_recv_from(&mut buf) {
                Ok((len, SocketAddr::V6(peer6))) => {
                    if !unique_peers.contains(&peer6) {
                        unique_peers.push(peer6);
                    }
                    batch.push((peer6, buf[..len].to_vec()));
                }
                Ok(_) => continue,
                Err(_) => break,
            }
        }
        if batch.is_empty() {
            continue;
        }
        // Query NETLINK_SOCK_DIAG fresh per wakeup batch in a single dump so a
        // reused ephemeral port never inherits a stale cookie while avoiding
        // per-datagram blocking pool hops and repeated full-table dumps.
        let query_peers = unique_peers.clone();
        let Ok(cookies) = tokio::task::spawn_blocking(move || {
            linux_sock::socket_cookies_v6_batch(&query_peers, local6, libc::IPPROTO_UDP)
        })
        .await
        else {
            continue;
        };
        let cur_ctx = ctx.load_full();
        for (peer6, payload) in batch.drain(..) {
            let Some(pos) = unique_peers.iter().position(|p| *p == peer6) else {
                continue;
            };
            let Some(cookie) = cookies.get(pos).copied().flatten() else {
                continue;
            };
            let Some(flow) = identify_v6(
                &map6,
                cookie,
                SocketAddr::V6(peer6),
                local,
                libc::IPPROTO_UDP as u32,
            ) else {
                continue;
            };
            hub.dispatch(&cur_ctx, flow, payload, &rt);
        }
    }
}

struct FromV6Socket(Arc<tokio::net::UdpSocket>);

struct V6SlotSink {
    sock: Arc<tokio::net::UdpSocket>,
    to: SocketAddr,
}

impl ReturnPath for FromV6Socket {
    fn open(&self, flow: &Intercepted) -> io::Result<Box<dyn ReturnSink>> {
        Ok(Box::new(V6SlotSink {
            sock: Arc::clone(&self.0),
            to: flow.src,
        }))
    }
}

impl ReturnSink for V6SlotSink {
    fn send(&mut self, payload: &[u8]) -> io::Result<()> {
        self.sock.try_send_to(payload, self.to).map(|_| ())
    }
}

impl Active for Running {
    fn replace(&self, ctx: Arc<EngineContext>) {
        self.runner.ctx.store(ctx);
    }

    fn healthy(&self) -> bool {
        !self.runner.is_finished()
    }

    fn stop(self: Box<Self>) -> Result<()> {
        let Running {
            runner,
            links,
            route,
        } = *self;
        drop(links);
        let stopped = runner.stop();
        drop(route);
        stopped
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Ipv6Addr;

    #[test]
    fn slot_addresses_round_trip_and_reject_other_hosts() {
        assert_eq!(slot_of("127.1.2.3".parse().unwrap()), Some(0x010203));
        assert_eq!(slot_of("::ffff:127.0.0.9".parse().unwrap()), Some(9));
        assert_eq!(slot_of("10.1.2.3".parse().unwrap()), None);
        assert_eq!(slot_of("::1".parse().unwrap()), None);
        assert_eq!(
            slot_of("fd70:6672:6f78::7f01:203".parse().unwrap()),
            Some(0x010203)
        );
        assert_eq!(slot_of("fd70:6672:6f78::7e01:203".parse().unwrap()), None);
        assert_eq!(slot_of("fd70:6672:6f79::7f01:203".parse().unwrap()), None);
        let net: ipnet::Ipv6Net = SLOT6_ROUTE.parse().unwrap();
        assert_eq!(net.prefix_len(), 104);
        assert_eq!(net.network().octets()[..12], progs::SLOT6_PREFIX);
        assert_eq!(net.network().octets()[12], 0x7f);
        assert_eq!(
            v6_cookie_key(0x1122_3344_5566_7788, 0x9abc),
            0x1122_3344_5566_7788 ^ (0xbc9a_u64 << 48)
        );
    }

    #[test]
    fn slot_values_parse_both_families() {
        let mut v = [0u8; VALUE_SIZE];
        v[..4].copy_from_slice(&[203, 0, 113, 5]);
        v[16..18].copy_from_slice(&443u16.to_be_bytes());
        v[18..20].copy_from_slice(&(libc::AF_INET as u16).to_ne_bytes());
        v[20..24].copy_from_slice(&77u32.to_ne_bytes());
        v[24..28].copy_from_slice(&6u32.to_ne_bytes());
        let slot = Slot::parse(&v).unwrap();
        assert_eq!(slot.dst, "203.0.113.5:443".parse().unwrap());
        assert_eq!((slot.pid, slot.protocol), (77, 6));
        v[..16].copy_from_slice(&"2001:db8::1".parse::<Ipv6Addr>().unwrap().octets());
        v[18..20].copy_from_slice(&(libc::AF_INET6 as u16).to_ne_bytes());
        assert_eq!(
            Slot::parse(&v).unwrap().dst,
            "[2001:db8::1]:443".parse().unwrap()
        );
        v[18..20].copy_from_slice(&1u16.to_ne_bytes());
        assert!(Slot::parse(&v).is_none());
    }

    /// The kernel's verifier is the real test of hand-written bytecode.
    #[test]
    fn every_hook_passes_the_verifier_when_privileged() {
        let Ok(map) = sys::create_map(VALUE_SIZE as u32, 16) else {
            eprintln!("skipped: no permission to create eBPF maps");
            return;
        };
        let map6 = sys::create_map_sized(8, VALUE_SIZE as u32, 16).unwrap();
        // The untranslated variant must load everywhere, the other one only
        // where the engine would use it.
        for (pidns_dev, pidns_ino) in [Some((0, 0)), sys::nested_pidns()].into_iter().flatten() {
            if pidns_ino != 0 && sys::missing_kernel().is_some() {
                eprintln!("skipped: container on an old kernel");
                continue;
            }
            for v6_slots in [false, true] {
                let p = progs::Params {
                    map_fd: map.as_raw_fd(),
                    map6_fd: if v6_slots { -1 } else { map6.as_raw_fd() },
                    pidns_dev,
                    pidns_ino,
                    own_tgid: std::process::id(),
                    netns: 1,
                    tcp_port: 40_000,
                    udp_port: 40_001,
                    tcp6_port: 40_002,
                    udp6_ports: std::array::from_fn(|i| 40_003 + i as u16),
                    v6_slots,
                };
                for (insns, attach) in [
                    (progs::rewrite(&p, false, false), CONNECT4),
                    (progs::rewrite(&p, true, false), CONNECT6),
                    (progs::rewrite(&p, false, true), SENDMSG4),
                    (progs::rewrite(&p, true, true), SENDMSG6),
                    (progs::restore(&p, false), RECVMSG4),
                    (progs::restore(&p, true), RECVMSG6),
                    (progs::restore(&p, false), GETPEERNAME4),
                    (progs::restore(&p, true), GETPEERNAME6),
                ] {
                    sys::load(&insns, attach).unwrap();
                }
            }
        }
    }
}
