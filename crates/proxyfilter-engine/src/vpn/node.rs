//! Routes that start at a VPN node. Every connection through one server and
//! login shares a signed-in session, and the rest of the route is opened
//! inside it.

use super::carrier::Carrier;
use super::session::{Session, VpnUdp};
use crate::chain::bare_host;
use crate::loop_guard::LoopGuard;
use crate::mixed::udp::wire;
use crate::tun::device::OutboundGuard;
use crate::upstream::UpstreamStream;
use anyhow::{bail, ensure, Context as _, Result};
use parking_lot::Mutex;
use proxyfilter_core::{NicMissingPolicy, ProxyNode, ProxyProtocol, UpstreamRoute};
use std::collections::HashMap;
use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::{Arc, LazyLock, Weak};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

/// Placing a PPTP call: the control connection's two exchanges.
const CALL_TIMEOUT: Duration = Duration::from_secs(20);
/// A session no connection has used for this long is hung up.
const IDLE: Duration = Duration::from_secs(600);
const SWEEP: Duration = Duration::from_secs(30);
/// A failed sign-in answers for the flows right behind it, so that a wrong
/// password is not tried once per connection.
const RETRY_PAUSE: Duration = Duration::from_secs(5);

#[derive(Clone, PartialEq, Eq, Hash)]
struct Key {
    host: String,
    port: u16,
    user: String,
    password: String,
    psk: Option<String>,
    nic: Option<String>,
    pptp: bool,
}

#[derive(Default)]
struct State {
    open: Option<(Link, Instant)>,
    failed: Option<(Instant, String)>,
}

type Slot = Arc<tokio::sync::Mutex<State>>;

static SESSIONS: LazyLock<Mutex<HashMap<Key, Slot>>> = LazyLock::new(Mutex::default);

/// A signed-in session and the server address it talks to.
#[derive(Clone)]
pub(crate) struct Link {
    pub session: Arc<Session>,
    pub server: SocketAddr,
}

/// How the socket to a VPN server leaves this machine.
pub(crate) struct Egress<'a> {
    pub loop_guard: &'a LoopGuard,
    pub outbound: OutboundGuard,
    pub nic: Option<&'a str>,
    pub nic_missing_policy: NicMissingPolicy,
}

impl Egress<'_> {
    /// The session of `route`'s entry node, signing in when there is none.
    /// `check` refuses server addresses this flow must not be sent to.
    pub(crate) async fn open(
        &self,
        route: &UpstreamRoute,
        check: impl Fn(SocketAddr) -> Result<()>,
    ) -> Result<Link> {
        let node = route.entry();
        crate::chain::check_route(route)?;
        let host = bare_host(&node.host);
        let mut servers = Vec::new();
        let mut refused = None;
        for address in crate::dns::resolve_node(node, host, node.port).await? {
            let address = SocketAddr::new(address.ip().to_canonical(), address.port());
            if address.ip().is_multicast() || address.ip().is_unspecified() {
                continue;
            }
            match check(address) {
                Ok(()) => servers.push(address),
                Err(error) => refused = Some(error),
            }
        }
        if servers.is_empty() {
            return Err(refused.unwrap_or_else(|| anyhow::anyhow!("无法解析 VPN 服务器地址")));
        }
        let link = self.shared(node, &servers).await?;
        // The address in use may be another of the name's than this flow saw.
        check(link.server)?;
        self.loop_guard.record_server(node, link.server.ip());
        Ok(link)
    }

    async fn shared(&self, node: &ProxyNode, servers: &[SocketAddr]) -> Result<Link> {
        let (Some(user), Some(password)) = (&node.username, &node.password) else {
            bail!("VPN 节点需要用户名和密码");
        };
        let nic = self.nic.or(node.bind_nic_id.as_deref());
        let key = Key {
            host: node.host.to_ascii_lowercase(),
            port: node.port,
            user: user.clone(),
            password: password.clone(),
            psk: node.ipsec_psk.clone(),
            nic: nic.map(str::to_owned),
            pptp: node.protocol == ProxyProtocol::Pptp,
        };
        let slot = Arc::clone(SESSIONS.lock().entry(key).or_default());
        let mut state = slot.lock().await;
        if let Some((link, used)) = &mut state.open {
            if link.session.is_alive() {
                *used = Instant::now();
                return Ok(link.clone());
            }
            state.open = None;
        }
        if let Some((at, why)) = &state.failed {
            ensure!(at.elapsed() >= RETRY_PAUSE, why.clone());
        }
        let mut last = None;
        for &server in servers.iter().take(2) {
            let signed_in = if node.protocol == ProxyProtocol::Pptp {
                self.sign_in_pptp(server, nic, user, password).await
            } else {
                let psk = node.ipsec_psk.as_deref();
                self.sign_in(server, nic, user, password, psk).await
            };
            match signed_in {
                Ok(session) => {
                    let link = Link { session, server };
                    state.open = Some((link.clone(), Instant::now()));
                    state.failed = None;
                    tokio::spawn(hang_up_when_idle(Arc::downgrade(&slot)));
                    return Ok(link);
                }
                Err(error) => last = Some(error),
            }
        }
        let error = last.context("无法连接 VPN 服务器")?;
        state.failed = Some((Instant::now(), format!("{error:#}")));
        Err(error)
    }

    async fn sign_in(
        &self,
        server: SocketAddr,
        nic: Option<&str>,
        user: &str,
        password: &str,
        psk: Option<&str>,
    ) -> Result<Arc<Session>> {
        let any: IpAddr = if server.is_ipv4() {
            Ipv4Addr::UNSPECIFIED.into()
        } else {
            Ipv6Addr::UNSPECIFIED.into()
        };
        let socket = crate::tun::upstream::bind_udp(
            server,
            any,
            nic,
            self.nic_missing_policy,
            self.outbound,
        )
        .await?;
        let carrier = match psk {
            Some(psk) => Carrier::ipsec(socket, server, psk).await?,
            None => Carrier::udp(socket, server),
        };
        Session::connect(carrier, user, password).await
    }

    async fn sign_in_pptp(
        &self,
        server: SocketAddr,
        nic: Option<&str>,
        user: &str,
        password: &str,
    ) -> Result<Arc<Session>> {
        ensure!(server.is_ipv4(), "PPTP 只支持 IPv4 服务器地址");
        // Before anything is sent: without the right to use GRE there is no link.
        let raw = gre_socket()?;
        let control = crate::tun::upstream::dial_guarded(
            self.loop_guard,
            server,
            nic,
            self.nic_missing_policy,
            self.outbound,
        )
        .await
        .context("无法连接 PPTP 服务器")?;
        let gre_to = SocketAddr::new(server.ip(), 0);
        // The server matches the GRE packets to the call by their source.
        raw.bind(&SocketAddr::new(control.local_addr()?.ip(), 0).into())?;
        if nic.is_none() || self.outbound.applies_with_explicit_nic() {
            self.outbound
                .protect(&raw, server)
                .context("PPTP 防回环失败")?;
        }
        let gre = tokio::net::UdpSocket::from_std(raw.into())?;
        if let Some(id) = nic {
            crate::nic::pin_interface(gre_to, id, self.nic_missing_policy, &gre).await?;
        }
        let call = super::pptp::Pptp::call(control, gre, gre_to, true);
        let pptp = tokio::time::timeout(CALL_TIMEOUT, call)
            .await
            .context("PPTP 服务器没有回应")??;
        Session::connect(Carrier::Pptp(Box::new(pptp)), user, password).await
    }
}

/// A raw socket for GRE, which only an administrator may open.
fn gre_socket() -> Result<socket2::Socket> {
    use socket2::{Domain, Protocol, Socket, Type};
    let socket = Socket::new(
        Domain::IPV4,
        Type::RAW,
        Some(Protocol::from(super::pptp::GRE)),
    )
    .map_err(|error| match error.kind() {
        io::ErrorKind::PermissionDenied => {
            anyhow::anyhow!("PPTP 需要管理员（root）权限才能收发 GRE 数据包")
        }
        _ => anyhow::Error::new(error).context("无法创建 GRE 套接字"),
    })?;
    socket.set_nonblocking(true)?;
    let _ = socket.set_recv_buffer_size(1024 * 1024);
    Ok(socket)
}

async fn hang_up_when_idle(slot: Weak<tokio::sync::Mutex<State>>) {
    loop {
        tokio::time::sleep(SWEEP).await;
        let Some(slot) = slot.upgrade() else {
            return;
        };
        let mut state = slot.lock().await;
        let Some((link, used)) = &mut state.open else {
            return;
        };
        if Arc::strong_count(&link.session) > 1 {
            *used = Instant::now();
        } else if used.elapsed() >= IDLE || !link.session.is_alive() {
            state.open = None;
            let no_active_failure = state
                .failed
                .as_ref()
                .is_none_or(|(at, _)| at.elapsed() >= RETRY_PAUSE);
            if no_active_failure {
                drop(state);
                let mut sessions = SESSIONS.lock();
                if Arc::strong_count(&slot) == 2 {
                    sessions.retain(|_, existing| !Arc::ptr_eq(existing, &slot));
                }
            }
            return;
        }
    }
}

/// Forget every session. One still carrying connections ends with the last of
/// them; the others hang up now.
pub fn disconnect_all() {
    SESSIONS.lock().clear();
}

/// For the app's exit: sign every session out and give the servers up to
/// `limit` to answer. A server left to find out by itself keeps the session,
/// and some keep sending to it.
pub fn hang_up_all(limit: Duration) {
    let slots: Vec<Slot> = SESSIONS.lock().drain().map(|(_, slot)| slot).collect();
    for slot in &slots {
        if let Ok(state) = slot.try_lock() {
            if let Some((link, _)) = &state.open {
                link.session.hang_up();
            }
        }
    }
    let until = Instant::now() + limit;
    while super::session::live() > 0 && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Datagrams from one VPN address to any destination.
pub(crate) struct VpnRelay {
    session: Arc<Session>,
    udp: VpnUdp,
}

impl VpnRelay {
    /// Send to `host:port`, a name being looked up through the link.
    pub(crate) async fn send_to(&self, host: &str, port: u16, payload: &[u8]) -> Result<()> {
        let address = self.session.resolve(bare_host(host)).await?;
        self.udp
            .send_to(payload, SocketAddr::from((address, port)))?;
        Ok(())
    }

    /// The next datagram, framed like a SOCKS5 UDP relay's reply so that the
    /// engines read both the same way.
    pub(crate) fn poll_recv_framed(
        &self,
        cx: &mut Context<'_>,
        buf: &mut [u8],
    ) -> Poll<io::Result<usize>> {
        let (n, from) = std::task::ready!(self.udp.poll_recv_from(cx, buf))?;
        let header = wire::header(from);
        if header.len() + n > buf.len() {
            return Poll::Ready(Err(io::ErrorKind::InvalidData.into()));
        }
        buf.copy_within(..n, header.len());
        buf[..header.len()].copy_from_slice(&header);
        Poll::Ready(Ok(header.len() + n))
    }
}

impl Link {
    pub(crate) fn relay(&self) -> io::Result<VpnRelay> {
        Ok(VpnRelay {
            udp: self.session.udp_bind()?,
            session: Arc::clone(&self.session),
        })
    }

    /// A connection to `host:port` along `route`, whose entry this link is.
    pub(crate) async fn connect_route(
        &self,
        route: &UpstreamRoute,
        host: &str,
        port: u16,
    ) -> Result<UpstreamStream> {
        let host = bare_host(host);
        let (first, first_port) = match route.onward().next() {
            Some(node) => (bare_host(&node.host), node.port),
            None => (host, port),
        };
        let address = self.session.resolve(first).await?;
        let stream = self
            .session
            .tcp_connect(SocketAddr::from((address, first_port)))
            .await
            .with_context(|| format!("经 VPN 连接 {first}:{first_port} 失败"))?;
        let local = stream.local_addr();
        // The peer is the VPN server: what the loop guard has to know.
        let mut stream = UpstreamStream::from_parts(Box::new(stream), local, self.server);
        let mut prev_fragment = false;
        let mut current: Option<&proxyfilter_core::ProxyNode> = None;
        for next in route.onward() {
            if let Some(via) = current {
                let split_before = prev_fragment && via.protocol.uses_tls();
                stream = crate::chain::tunnel_with_tls_fragment(
                    stream,
                    via,
                    bare_host(&next.host),
                    next.port,
                    split_before,
                )
                .await?;
                prev_fragment = crate::chain::next_tls_fragment(prev_fragment, via);
            }
            current = Some(next);
        }
        if let Some(exit) = current {
            let split_before = prev_fragment && exit.protocol.uses_tls();
            stream = crate::chain::tunnel_with_tls_fragment(stream, exit, host, port, split_before)
                .await?;
            prev_fragment = crate::chain::next_tls_fragment(prev_fragment, exit);
        }
        if prev_fragment {
            stream = crate::chain::wrap_tls_fragment(stream);
        }
        Ok(stream)
    }
}
