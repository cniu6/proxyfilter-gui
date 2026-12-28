//! Linux gateway mode: other devices that use this machine as their gateway
//! have their TCP and UDP relayed by the rules. nftables TPROXY takes what
//! arrives from the local network; nothing this machine itself sends is
//! touched, and no port is opened to the network. See [`rules`].
//!
//! It runs only while the user has this mode selected. ICMP and other protocols
//! are not handled, and no system setting (IP forwarding included) is changed.

pub(crate) mod rules;

use super::nft::{self, stale, Spoofed};
use super::{cmd, Active};
use crate::process::RunningProcessInfo;
use crate::transparent::linux_sock;
use crate::transparent::runner::{self, Runner};
use crate::transparent::serve::tcp_accept_loop;
use crate::transparent::udp::UdpHub;
use crate::transparent::{Intercepted, Relay};
use crate::tun::device::OutboundGuard;
use crate::EngineContext;
use anyhow::{Context, Result};
use arc_swap::ArcSwap;
use proxyfilter_core::EngineMode;
use rules::Ports;
use std::net::{SocketAddr, TcpListener, UdpSocket};
use std::sync::Arc;
use tokio::sync::watch;

/// Our own upstream connections are locally generated, so they never pass the
/// incoming-packet rules and need no mark.
const RELAY: Relay = Relay {
    mode: EngineMode::Gateway,
    unknown_name: "lan-client",
    guard: OutboundGuard::None,
};

struct Sockets {
    tcp4: TcpListener,
    udp4: UdpSocket,
    /// Both or neither: a host without IPv6 relays IPv4 only.
    v6: Option<(TcpListener, UdpSocket)>,
}

impl Sockets {
    fn bind() -> Result<Self> {
        const NEEDS: &str = "无法创建 TPROXY 套接字（需要 root 或 CAP_NET_ADMIN）";
        let tcp4 = linux_sock::tproxy_tcp_listener("127.0.0.1:0".parse()?).context(NEEDS)?;
        let udp4 = linux_sock::tproxy_listener("127.0.0.1:0".parse()?).context(NEEDS)?;
        let v6 = linux_sock::tproxy_tcp_listener("[::1]:0".parse()?)
            .ok()
            .zip(linux_sock::tproxy_listener("[::1]:0".parse()?).ok());
        tcp4.set_nonblocking(true)?;
        udp4.set_nonblocking(true)?;
        if let Some((tcp, udp)) = &v6 {
            tcp.set_nonblocking(true)?;
            udp.set_nonblocking(true)?;
        }
        Ok(Self { tcp4, udp4, v6 })
    }

    fn ports(&self) -> Result<Ports> {
        let v6 = match &self.v6 {
            Some((tcp, udp)) => Some((tcp.local_addr()?.port(), udp.local_addr()?.port())),
            None => None,
        };
        Ok(Ports {
            tcp4: self.tcp4.local_addr()?.port(),
            udp4: self.udp4.local_addr()?.port(),
            v6,
        })
    }
}

pub(crate) fn start(ctx: Arc<EngineContext>) -> Result<Box<dyn Active>> {
    match stale::reclaim(&rules::ENTRIES, cmd::run, stale::listening) {
        Ok(true) => {
            tracing::warn!("removed gateway leftovers of an instance that did not stop cleanly")
        }
        Ok(false) => {}
        Err(err) => tracing::debug!(%err, "gateway leftover check failed"),
    }
    let sockets = Sockets::bind()?;
    let ports = sockets.ports()?;
    let runner = Runner::spawn("gateway", ctx, move |ctx, stop, ready| async move {
        let result = serve(sockets, ctx, stop.clone());
        let ok = result.is_ok();
        let _ = ready.send(result);
        if ok {
            let mut stop = stop;
            runner::stopped(&mut stop).await;
        }
    })?;
    let installed = match rules::install(ports) {
        Ok(installed) => installed,
        Err(err) => {
            let _ = runner.stop();
            return Err(err.context("安装局域网网关规则失败"));
        }
    };
    Ok(nft::running(runner, installed, None))
}

fn serve(
    sockets: Sockets,
    ctx: Arc<ArcSwap<EngineContext>>,
    stop: watch::Receiver<bool>,
) -> Result<()> {
    let (tcp6, udp6) = sockets.v6.unzip();
    for listener in [Some(sockets.tcp4), tcp6].into_iter().flatten() {
        let listener = tokio::net::TcpListener::from_std(listener)?;
        tokio::spawn(tcp_accept_loop(
            listener,
            Arc::clone(&ctx),
            RELAY,
            stop.clone(),
            // TPROXY keeps the client's destination as the local address.
            move |sock, peer| {
                admit(Intercepted {
                    src: peer,
                    dst: sock.local_addr().ok()?,
                    domain: None,
                    owner: None,
                    local: None,
                })
            },
        ));
    }
    for udp in [Some(sockets.udp4), udp6].into_iter().flatten() {
        let sock = tokio::net::UdpSocket::from_std(udp)?;
        let hub = UdpHub::new(RELAY, Arc::new(Spoofed { mark: 0 }));
        tokio::spawn(nft::udp_loop(
            sock,
            Arc::clone(&ctx),
            stop.clone(),
            hub,
            admit,
        ));
    }
    Ok(())
}

/// Name a flow after the device it came from, and refuse one aimed at this
/// machine's loopback: only something on this machine that connected straight
/// to a listener looks like that, and relaying it would loop.
fn admit(mut flow: Intercepted) -> Option<Intercepted> {
    if flow.dst.ip().is_loopback() || flow.dst.ip().is_unspecified() {
        return None;
    }
    flow.owner = Some(device(flow.src));
    Some(flow)
}

/// The device stands where the app name does, so connections show which device
/// they are from and a rule can name its address.
fn device(src: SocketAddr) -> RunningProcessInfo {
    RunningProcessInfo {
        pid: 0,
        name: src.ip().to_canonical().to_string(),
        path: String::new(),
        is_proxy_core: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flow(dst: &str) -> Intercepted {
        Intercepted {
            src: "192.168.1.20:5000".parse().unwrap(),
            dst: dst.parse().unwrap(),
            domain: None,
            owner: None,
            local: None,
        }
    }

    #[test]
    fn flows_are_named_after_the_device_and_never_loop_back() {
        let owner = admit(flow("203.0.113.5:443")).unwrap().owner.unwrap();
        assert_eq!((owner.pid, owner.name.as_str()), (0, "192.168.1.20"));
        assert!(admit(flow("127.0.0.1:8765")).is_none());
        assert!(admit(flow("[::1]:8765")).is_none());
    }
}
