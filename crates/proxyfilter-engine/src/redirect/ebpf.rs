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
//!
//! A native IPv6 destination gets an IPv6 slot address `fd70:6672:6f78::7fab:cdef`
//! instead: the kernel refuses an unconnected IPv6 UDP send that a hook
//! rewrote to an IPv4-mapped address. A local route makes that prefix this
//! host's on `lo` while the engine runs. Without IPv6, or if the route cannot
//! be added, IPv6 destinations keep the IPv4-mapped slot address.

mod asm;
mod progs;
mod slot;
mod sys;

use super::{cmd, Active};
use crate::os_compat::cgroup2_root;
use crate::transparent::linux_sock;
use crate::transparent::runner::{self, Runner};
use crate::transparent::serve::tcp_accept_loop;
use crate::transparent::udp::{ReturnPath, ReturnSink, UdpHub};
use crate::transparent::{Intercepted, Relay};
use crate::tun::device::OutboundGuard;
use crate::EngineContext;
use anyhow::{Context, Result};
use arc_swap::ArcSwap;
use proxyfilter_core::EngineMode;
use slot::{identify, VALUE_SIZE};
#[cfg(test)]
use slot::{slot_of, Slot};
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

struct Running {
    runner: Runner,
    /// Dropping these detaches the hooks; they go before the listeners close.
    links: Vec<OwnedFd>,
    /// Removed last, once no hook hands out IPv6 slot addresses.
    route: Option<SlotRoute>,
}

/// The local route that makes every IPv6 slot address this host's.
const SLOT6_ROUTE: &str = "fd70:6672:6f78::7f00:0/104";

/// Removes the slot route when dropped.
struct SlotRoute;

impl SlotRoute {
    fn args(verb: &'static str) -> [&'static str; 9] {
        [
            "-6",
            "route",
            verb,
            "local",
            SLOT6_ROUTE,
            "dev",
            "lo",
            "table",
            "local",
        ]
    }

    /// `replace` also takes over a route left behind by a crash.
    fn install() -> Result<Self> {
        cmd::run("ip", &Self::args("replace"))?;
        Ok(Self)
    }
}

impl Drop for SlotRoute {
    fn drop(&mut self) {
        let _ = cmd::run("ip", &Self::args("del"));
    }
}

/// Listeners for IPv6 slot addresses, on the same port numbers as the IPv4
/// ones, plus the route. `None` when the host has no IPv6 or a piece fails.
fn ipv6_slots(
    tcp_port: u16,
    udp_port: u16,
) -> Option<(std::net::TcpListener, UdpSocket, SlotRoute)> {
    if !std::path::Path::new("/proc/sys/net/ipv6").exists() {
        return None;
    }
    let tcp = linux_sock::device_tcp_listener(tcp_port, "lo", true).ok()?;
    let udp = linux_sock::pktinfo_listener(udp_port, "lo", true).ok()?;
    tcp.set_nonblocking(true).ok()?;
    let route = SlotRoute::install().ok()?;
    Some((tcp, udp, route))
}

pub(crate) fn start(ctx: Arc<EngineContext>) -> Result<Box<dyn Active>> {
    let root = cgroup2_root().context("找不到 cgroup v2 挂载点，eBPF 钩子需要 cgroup v2")?;
    let cgroup: OwnedFd = std::fs::File::open(&root)
        .with_context(|| format!("无法打开 {}", root.display()))?
        .into();
    let netns =
        sys::netns_cookie().context("无法读取网络命名空间标识（需要 Linux 5.14 或更新）")?;
    let tcp =
        linux_sock::device_tcp_listener(0, "lo", false).context("无法在 lo 上监听（需要 root）")?;
    let udp =
        linux_sock::pktinfo_listener(0, "lo", false).context("无法在 lo 上创建 UDP 套接字")?;
    tcp.set_nonblocking(true)?;
    let (tcp_port, udp_port) = (tcp.local_addr()?.port(), udp.local_addr()?.port());
    let (v6, route) = match ipv6_slots(tcp_port, udp_port) {
        Some((tcp6, udp6, route)) => (Some((tcp6, udp6)), Some(route)),
        None => (None, None),
    };
    let map = Arc::new(
        sys::create_map(VALUE_SIZE as u32, SLOTS)
            .context("无法创建 eBPF map（需要 root 或 CAP_BPF）")?,
    );
    let params = progs::Params {
        map_fd: map.as_raw_fd(),
        own_tgid: std::process::id(),
        netns,
        tcp_port,
        udp_port,
        v6_slots: v6.is_some(),
    };
    // Load everything before attaching anything, so a refusal changes nothing.
    let required = [
        (progs::rewrite(&params, false, false), CONNECT4),
        (progs::rewrite(&params, true, false), CONNECT6),
        (progs::rewrite(&params, false, true), SENDMSG4),
        (progs::rewrite(&params, true, true), SENDMSG6),
        (progs::restore(&params, false), RECVMSG4),
        (progs::restore(&params, true), RECVMSG6),
    ];
    let optional = [
        (progs::restore(&params, false), GETPEERNAME4),
        (progs::restore(&params, true), GETPEERNAME6),
    ];
    let mut loaded = Vec::new();
    for (insns, attach) in &required {
        loaded.push((sys::load(insns, *attach)?, *attach, true));
    }
    for (insns, attach) in &optional {
        if let Ok(fd) = sys::load(insns, *attach) {
            loaded.push((fd, *attach, false));
        }
    }

    let serve_map = Arc::clone(&map);
    let runner = Runner::spawn("ebpf-redirect", ctx, move |ctx, stop, ready| async move {
        let mut result = serve(
            tcp,
            udp,
            Arc::clone(&serve_map),
            Arc::clone(&ctx),
            stop.clone(),
        );
        if let (Ok(()), Some((tcp6, udp6))) = (&result, v6) {
            result = serve(tcp6, udp6, serve_map, ctx, stop.clone());
        }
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

fn serve(
    tcp: std::net::TcpListener,
    udp: UdpSocket,
    map: Arc<OwnedFd>,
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
    let udp = Arc::new(tokio::net::UdpSocket::from_std(udp)?);
    tokio::spawn(udp_loop(udp, map, ctx, stop));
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
        // IPv6 slot addresses: the prefix, 0x7f, then the slot.
        assert_eq!(
            slot_of("fd70:6672:6f78::7f01:203".parse().unwrap()),
            Some(0x010203)
        );
        assert_eq!(slot_of("fd70:6672:6f78::7e01:203".parse().unwrap()), None);
        assert_eq!(slot_of("fd70:6672:6f79::7f01:203".parse().unwrap()), None);
        // The route covers exactly the slot addresses.
        let net: ipnet::Ipv6Net = SLOT6_ROUTE.parse().unwrap();
        assert_eq!(net.prefix_len(), 104);
        assert_eq!(net.network().octets()[..12], progs::SLOT6_PREFIX);
        assert_eq!(net.network().octets()[12], 0x7f);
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
        for v6_slots in [false, true] {
            let p = progs::Params {
                map_fd: map.as_raw_fd(),
                own_tgid: std::process::id(),
                netns: 1,
                tcp_port: 40_000,
                udp_port: 40_001,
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
