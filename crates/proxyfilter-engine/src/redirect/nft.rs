//! Linux nftables per-app redirect: no TUN device, no routes for other
//! traffic, and nothing loaded into the apps. See [`ruleset`] for the rules.

pub(crate) mod ruleset;
pub(crate) mod stale;

use super::{cmd, Active};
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
use ruleset::{Ports, BYPASS_MARK};
use std::io;
use std::net::{SocketAddr, TcpListener, UdpSocket};
use std::os::fd::AsRawFd;
use std::sync::Arc;
use tokio::io::Interest;
use tokio::sync::watch;

const RELAY: Relay = Relay {
    mode: EngineMode::NftRedirect,
    unknown_name: "nft-client",
    guard: OutboundGuard::FwMark(BYPASS_MARK),
};

struct Sockets {
    tcp4: TcpListener,
    tcp6: Option<TcpListener>,
    udp4: UdpSocket,
    udp6: Option<UdpSocket>,
}

impl Sockets {
    /// Bind all loopback sockets. IPv6 is skipped when the host has it disabled.
    fn bind() -> Result<Self> {
        let tcp4 = TcpListener::bind("127.0.0.1:0").context("无法监听 127.0.0.1")?;
        let udp4 = linux_sock::tproxy_listener("127.0.0.1:0".parse()?)
            .context("无法创建 TPROXY 套接字（需要 root 或 CAP_NET_ADMIN）")?;
        let tcp6 = TcpListener::bind("[::1]:0").ok();
        let udp6 = match tcp6 {
            Some(_) => linux_sock::tproxy_listener("[::1]:0".parse()?).ok(),
            None => None,
        };
        for sock in [Some(&tcp4), tcp6.as_ref()].into_iter().flatten() {
            sock.set_nonblocking(true)?;
        }
        for sock in [Some(&udp4), udp6.as_ref()].into_iter().flatten() {
            sock.set_nonblocking(true)?;
        }
        Ok(Self {
            tcp4,
            tcp6,
            udp4,
            udp6,
        })
    }

    fn ports(&self) -> Result<Ports> {
        let port = |a: io::Result<SocketAddr>| a.map(|a| a.port());
        Ok(Ports {
            tcp4: port(self.tcp4.local_addr())?,
            tcp6: self
                .tcp6
                .as_ref()
                .map(|s| port(s.local_addr()))
                .transpose()?,
            udp4: port(self.udp4.local_addr())?,
            // TPROXY for IPv6 UDP needs the matching TCP side too.
            udp6: self
                .udp6
                .as_ref()
                .map(|s| port(s.local_addr()))
                .transpose()?,
        })
    }
}

struct Running {
    runner: Runner,
    rules: ruleset::Installed,
    /// Lets our other sockets (node probes, Mixed) skip `rules` too. Otherwise
    /// the local relay accepts a probe at once and a dead node looks healthy.
    _own_sockets: Option<crate::loop_guard::capture::Capture>,
    /// Undoes `rules` if this process is killed before [`Active::stop`].
    guard: Option<crate::kill_guard::Guard>,
}

/// Bind, start the loops, then point the OS at them.
pub(crate) fn start(ctx: Arc<EngineContext>) -> Result<Box<dyn Active>> {
    // A killed instance leaves a table that blackholes every TCP connection.
    // Check before binding, so a reused port cannot look like a live owner.
    match stale::reclaim(&ruleset::ENTRIES, super::cmd::run, stale::listening) {
        Ok(true) => {
            tracing::warn!("removed nftables leftovers of an instance that did not stop cleanly")
        }
        Ok(false) => {}
        Err(err) => tracing::debug!(%err, "nftables leftover check failed"),
    }
    let sockets = Sockets::bind()?;
    let ports = sockets.ports()?;
    let own_sockets = ctx.loop_guard.capture(RELAY.guard);
    let runner = Runner::spawn("nft-redirect", ctx, move |ctx, stop, ready| async move {
        let result = serve(sockets, ctx, stop.clone());
        let ok = result.is_ok();
        let _ = ready.send(result);
        if ok {
            let mut stop = stop;
            runner::stopped(&mut stop).await;
        }
    })?;
    let rules = match ruleset::install(ports) {
        Ok(rules) => rules,
        Err(err) => {
            let _ = runner.stop();
            return Err(err.context("安装 nftables 重定向规则失败"));
        }
    };
    Ok(running(runner, rules, Some(own_sockets)))
}

/// The running state shared with the gateway mode: arm the watcher that undoes
/// `rules` if this process is killed.
pub(super) fn running(
    runner: Runner,
    rules: ruleset::Installed,
    own_sockets: Option<crate::loop_guard::capture::Capture>,
) -> Box<dyn Active> {
    let undo = rules.undo_commands();
    let undo: Vec<_> = undo
        .iter()
        .map(|(bin, args)| (bin.as_path(), args.clone()))
        .collect();
    let guard = crate::kill_guard::Guard::arm(&undo);
    if guard.is_none() {
        tracing::warn!("could not start the nftables cleanup watcher; a killed process leaves its rules until the next start");
    }
    Box::new(Running {
        runner,
        rules,
        _own_sockets: own_sockets,
        guard,
    })
}

/// Spawn the accept and receive loops on the current runtime.
fn serve(
    sockets: Sockets,
    ctx: Arc<ArcSwap<EngineContext>>,
    stop: watch::Receiver<bool>,
) -> Result<()> {
    let tcp = [(sockets.tcp4, false)]
        .into_iter()
        .chain(sockets.tcp6.map(|s| (s, true)));
    for (listener, v6) in tcp {
        let listener = tokio::net::TcpListener::from_std(listener)?;
        tokio::spawn(tcp_accept_loop(
            listener,
            Arc::clone(&ctx),
            RELAY,
            stop.clone(),
            move |sock, peer| {
                let dst = linux_sock::original_dst(sock.as_raw_fd(), v6).ok()?;
                Some(Intercepted {
                    src: peer,
                    dst,
                    domain: None,
                    owner: None,
                    local: None,
                })
            },
        ));
    }
    for udp in [Some(sockets.udp4), sockets.udp6].into_iter().flatten() {
        let sock = tokio::net::UdpSocket::from_std(udp)?;
        let hub = UdpHub::new(RELAY, Arc::new(Spoofed { mark: BYPASS_MARK }));
        tokio::spawn(udp_loop(sock, Arc::clone(&ctx), stop.clone(), hub, Some));
    }
    Ok(())
}

/// Receive TPROXY-diverted datagrams into `hub`. `admit` may label a flow or
/// refuse it.
pub(super) async fn udp_loop(
    sock: tokio::net::UdpSocket,
    ctx: Arc<ArcSwap<EngineContext>>,
    mut stop: watch::Receiver<bool>,
    mut hub: UdpHub,
    admit: fn(Intercepted) -> Option<Intercepted>,
) {
    let rt = tokio::runtime::Handle::current();
    let mut buf = vec![0u8; 65_535];
    loop {
        tokio::select! {
            _ = runner::stopped(&mut stop) => return,
            ready = sock.readable() => if ready.is_err() { return },
        }
        let fd = sock.as_raw_fd();
        while let Ok(got) = sock.try_io(Interest::READABLE, || linux_sock::recv(fd, &mut buf)) {
            let Some(dst) = got.orig_dst else { continue };
            let flow = Intercepted {
                src: got.src,
                dst,
                domain: None,
                owner: None,
                local: None,
            };
            let Some(flow) = admit(flow) else { continue };
            hub.dispatch(&ctx.load_full(), flow, buf[..got.len].to_vec(), &rt);
        }
    }
}

/// Replies leave from the app's original destination. The socket stays
/// unconnected: TPROXY hands a connected socket with a matching four-tuple the
/// app's next datagrams, which would bypass our listener.
pub(super) struct Spoofed {
    /// Keeps the replies out of this machine's own redirect; 0 for none.
    pub mark: u32,
}

struct SpoofedSink {
    sock: UdpSocket,
    to: SocketAddr,
}

impl ReturnPath for Spoofed {
    fn open(&self, flow: &Intercepted) -> io::Result<Box<dyn ReturnSink>> {
        let sock = linux_sock::spoofed_sender(flow.dst, self.mark)?;
        sock.set_nonblocking(true)?;
        Ok(Box::new(SpoofedSink { sock, to: flow.src }))
    }
}

impl ReturnSink for SpoofedSink {
    fn send(&mut self, payload: &[u8]) -> io::Result<()> {
        self.sock.send_to(payload, self.to).map(|_| ())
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
        let Self {
            runner,
            mut rules,
            guard,
            _own_sockets,
        } = *self;
        let cleanup = rules.stop(cmd::run);
        if cleanup.is_ok() {
            if let Some(guard) = guard {
                guard.disarm();
            }
        } else {
            // Keep the cleanup watcher alive when rule removal fails so it can
            // still undo leftover rules when this process exits.
            std::mem::forget(guard);
        }
        cleanup.and(runner.stop())
    }
}
