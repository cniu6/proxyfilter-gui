//! One signed-in VPN link and a TCP/IP stack of its own on it, so that
//! connections can be opened through the VPN without touching the system's
//! adapters or routes. A driver task owns the socket to the server; streams
//! and datagram sockets work on the stack under its lock.

use super::carrier::Carrier;
use super::l2tp::{self, L2tp};
use super::ppp::{Lease, Ppp};
use anyhow::{anyhow, bail, Result};
use parking_lot::Mutex;
use smoltcp::iface::{Config, Interface, SocketHandle, SocketSet};
use smoltcp::phy::{Device, DeviceCapabilities, Medium, RxToken, TxToken};
use smoltcp::socket::{tcp, udp};
use smoltcp::time::Instant as SmolInstant;
use smoltcp::wire::{HardwareAddress, IpAddress, IpCidr, IpEndpoint};
use std::collections::{HashMap, VecDeque};
use std::future::poll_fn;
use std::io;
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4};
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::{Duration, Instant};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::sync::{watch, Notify};

/// Signing in: the tunnel, the call and PPP.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(30);
const TCP_CONNECT_TIMEOUT: Duration = Duration::from_secs(20);
/// How long a name looked up through the link is believed.
const NAME_TTL: Duration = Duration::from_secs(60);
const NAMES: usize = 512;
const TCP_BUFFER: usize = 256 * 1024;
const UDP_BUFFER: usize = 128 * 1024;
const UDP_PACKETS: usize = 64;
/// How long hanging up waits for each answer.
const HANG_UP_STEP: Duration = Duration::from_secs(1);
/// Largest IPv4 packet on the link, small enough to travel inside UDP without
/// fragments on an ordinary 1500-byte path.
pub(crate) const LINK_MTU: u16 = 1360;

#[derive(Default)]
pub(super) struct Queue {
    pub(super) rx: VecDeque<Vec<u8>>,
    pub(super) tx: VecDeque<Vec<u8>>,
}

pub(super) struct Rx(Vec<u8>);
impl RxToken for Rx {
    fn consume<R, F: FnOnce(&[u8]) -> R>(self, f: F) -> R {
        f(&self.0)
    }
}

pub(super) struct Tx<'a>(&'a mut VecDeque<Vec<u8>>);
impl TxToken for Tx<'_> {
    fn consume<R, F: FnOnce(&mut [u8]) -> R>(self, len: usize, f: F) -> R {
        let mut packet = vec![0; len];
        let result = f(&mut packet);
        self.0.push_back(packet);
        result
    }
}

impl Device for Queue {
    type RxToken<'a> = Rx;
    type TxToken<'a> = Tx<'a>;

    fn receive(&mut self, _now: SmolInstant) -> Option<(Rx, Tx<'_>)> {
        let packet = self.rx.pop_front()?;
        Some((Rx(packet), Tx(&mut self.tx)))
    }

    fn transmit(&mut self, _now: SmolInstant) -> Option<Tx<'_>> {
        Some(Tx(&mut self.tx))
    }

    fn capabilities(&self) -> DeviceCapabilities {
        let mut caps = DeviceCapabilities::default();
        caps.medium = Medium::Ip;
        caps.max_transmission_unit = usize::from(LINK_MTU);
        caps
    }
}

/// What stands between the carrier and PPP. L2TP has a tunnel of its own to
/// run; PPTP's is its control connection, which the carrier holds.
enum Tunnel {
    L2tp(L2tp),
    Direct,
}

impl Tunnel {
    fn on_timer(&mut self, now: Instant) {
        if let Self::L2tp(l2tp) = self {
            l2tp.on_timer(now);
        }
    }

    fn is_open(&self) -> bool {
        match self {
            Self::L2tp(l2tp) => l2tp.is_open(),
            Self::Direct => true,
        }
    }

    fn is_confirmed(&self) -> bool {
        match self {
            Self::L2tp(l2tp) => l2tp.is_confirmed(),
            Self::Direct => true,
        }
    }

    fn failure(&self) -> Option<l2tp::Failure> {
        match self {
            Self::L2tp(l2tp) => l2tp.failure(),
            Self::Direct => None,
        }
    }

    /// The datagram carrying one PPP frame.
    fn data(&self, frame: &[u8]) -> Vec<u8> {
        match self {
            Self::L2tp(l2tp) => l2tp.data(frame),
            Self::Direct => frame.to_vec(),
        }
    }

    fn take_output(&mut self) -> Vec<Vec<u8>> {
        match self {
            Self::L2tp(l2tp) => l2tp.take_output(),
            Self::Direct => Vec::new(),
        }
    }

    fn receive<'a>(&mut self, datagram: &'a [u8], now: Instant) -> Option<&'a [u8]> {
        match self {
            Self::L2tp(l2tp) => l2tp.receive(datagram, now),
            Self::Direct => Some(datagram),
        }
    }

    fn close(&mut self, now: Instant) {
        if let Self::L2tp(l2tp) = self {
            l2tp.close(now);
        }
    }

    fn settled(&self) -> bool {
        match self {
            Self::L2tp(l2tp) => l2tp.settled(),
            Self::Direct => true,
        }
    }
}

struct Inner {
    link: Tunnel,
    /// PPP has to encrypt: nothing under it does.
    encrypt: bool,
    ppp: Option<Ppp>,
    device: Queue,
    iface: Interface,
    sockets: SocketSet<'static>,
    /// TCP sockets whose stream is gone, until the close has finished.
    closing: Vec<SocketHandle>,
    port: u16,
    started: Instant,
    /// Set once the link can carry no more.
    dead: Option<String>,
    /// The owner dropped the session.
    abandoned: bool,
}

impl Inner {
    fn now(&self) -> SmolInstant {
        SmolInstant::from_micros(self.started.elapsed().as_micros() as i64)
    }

    fn local_port(&mut self) -> u16 {
        self.port = self.port.checked_add(1).unwrap_or(49_152);
        self.port
    }

    /// Move everything along; returns the datagrams to send to the server.
    fn turn(&mut self, user: &str, password: &str) -> Vec<Vec<u8>> {
        let now = Instant::now();
        self.link.on_timer(now);
        if self.link.is_open() && self.ppp.is_none() {
            let ppp = Ppp::new(user, password, LINK_MTU, now);
            self.ppp = Some(if self.encrypt { ppp.encrypted() } else { ppp });
        }
        let mut frames = Vec::new();
        if let Some(ppp) = &mut self.ppp {
            ppp.on_timer(now);
            let at = self.now();
            self.iface.poll(at, &mut self.device, &mut self.sockets);
        }
        if let Some(ppp) = &mut self.ppp {
            for packet in self.device.tx.drain(..) {
                frames.push(ppp.ip_frame(&packet));
            }
        }
        if let Some(ppp) = &mut self.ppp {
            // Control frames go ahead of data queued behind them.
            let mut control = ppp.take_output();
            control.append(&mut frames);
            frames = control;
            if let Some(failure) = ppp.failure() {
                self.dead.get_or_insert_with(|| failure.to_string());
            }
        }
        if let Some(failure) = self.link.failure() {
            self.dead.get_or_insert_with(|| failure.to_string());
        }
        self.sweep();
        let mut out = Vec::new();
        if self.link.is_open() {
            out.extend(frames.iter().map(|frame| self.link.data(frame)));
        }
        let mut datagrams = self.link.take_output();
        datagrams.append(&mut out);
        datagrams
    }

    fn receive(&mut self, datagram: &[u8]) {
        let now = Instant::now();
        let Some(frame) = self.link.receive(datagram, now) else {
            return;
        };
        if let Some(ppp) = &mut self.ppp {
            let packet = ppp.receive(frame, now).map(<[u8]>::to_vec);
            if let Some(packet) = packet {
                self.device.rx.push_back(packet);
                // Take it in before the next one arrives.
                let at = self.now();
                self.iface.poll(at, &mut self.device, &mut self.sockets);
            }
        }
    }

    /// Only the server's own goodbye ends the session; other receive errors
    /// are left to the timers.
    fn ended_by(&mut self, error: &io::Error) {
        if error.kind() == io::ErrorKind::ConnectionAborted {
            self.dead.get_or_insert_with(|| error.to_string());
        }
    }

    fn sweep(&mut self) {
        let sockets = &mut self.sockets;
        self.closing.retain(|&handle| {
            let closed = sockets.get_mut::<tcp::Socket>(handle).state() == tcp::State::Closed;
            if closed {
                sockets.remove(handle);
            }
            !closed
        });
    }

    /// End every connection, waking whoever waits on one.
    fn abort_all(&mut self) {
        for (_, socket) in self.sockets.iter_mut() {
            match socket {
                smoltcp::socket::Socket::Tcp(tcp) => tcp.abort(),
                smoltcp::socket::Socket::Udp(udp) => udp.close(),
            }
        }
    }

    fn check_alive(&self) -> io::Result<()> {
        match &self.dead {
            Some(why) => Err(io::Error::new(
                io::ErrorKind::ConnectionAborted,
                why.clone(),
            )),
            None => Ok(()),
        }
    }
}

struct Shared {
    inner: Mutex<Inner>,
    /// Something was written, opened or closed.
    wake: Notify,
}

/// A VPN link that is up. Dropping it hangs up.
pub(crate) struct Session {
    shared: Arc<Shared>,
    lease: Lease,
    /// Names already looked up through this link.
    names: Mutex<HashMap<String, (Instant, Ipv4Addr)>>,
}

impl Drop for Session {
    fn drop(&mut self) {
        self.shared.inner.lock().abandoned = true;
        self.shared.wake.notify_one();
    }
}

/// Drivers still running, so that exit knows when every server was told.
static LIVE: AtomicUsize = AtomicUsize::new(0);

pub(super) fn live() -> usize {
    LIVE.load(Ordering::Acquire)
}

/// Marks the session over even when the runtime drops the driver part-way.
struct Ended(Arc<Shared>);

impl Drop for Ended {
    fn drop(&mut self) {
        let mut inner = self.0.inner.lock();
        inner.dead.get_or_insert_with(|| "VPN 连接已关闭".into());
        inner.abort_all();
        drop(inner);
        LIVE.fetch_sub(1, Ordering::Release);
    }
}

async fn drive(
    shared: Arc<Shared>,
    mut carrier: Carrier,
    user: String,
    password: String,
    state: watch::Sender<Option<Result<Lease, String>>>,
) {
    LIVE.fetch_add(1, Ordering::Release);
    let _ended = Ended(Arc::clone(&shared));
    let mut buf = vec![0; 65_535];
    let mut up = false;
    // Hanging up, in order: PPP first, then the call and the tunnel.
    let mut leaving_ppp: Option<Instant> = None;
    let mut leaving_link: Option<Instant> = None;
    loop {
        let (mut datagrams, delay, dead) = {
            let mut inner = shared.inner.lock();
            if inner.abandoned && leaving_ppp.is_none() {
                leaving_ppp = Some(Instant::now());
                if let Some(ppp) = &mut inner.ppp {
                    ppp.close();
                }
            }
            let mut datagrams = inner.turn(&user, &password);
            if let Some(since) = leaving_ppp {
                let ppp_done = inner.ppp.as_ref().is_none_or(|p| p.failure().is_some());
                if leaving_link.is_none() && (ppp_done || since.elapsed() >= HANG_UP_STEP) {
                    leaving_link = Some(Instant::now());
                    inner.link.close(Instant::now());
                    datagrams.extend(inner.link.take_output());
                }
                let gone = leaving_link
                    .is_some_and(|since| inner.link.settled() || since.elapsed() >= HANG_UP_STEP);
                // A link ending is what was asked for, not a fault.
                if gone && inner.dead.is_none() {
                    inner.dead = Some("VPN 连接已关闭".into());
                }
            }
            if !up {
                if let Some(lease) = inner.ppp.as_ref().and_then(Ppp::lease) {
                    up = true;
                    configure(&mut inner.iface, &lease);
                    let _ = state.send(Some(Ok(lease)));
                }
            }
            let at = inner.now();
            let Inner { iface, sockets, .. } = &mut *inner;
            let delay = iface
                .poll_delay(at, sockets)
                .map_or(Duration::from_millis(500), |d| {
                    Duration::from_micros(d.total_micros()).min(Duration::from_millis(500))
                });
            let dead = inner.dead.clone();
            if dead.is_some() {
                inner.abort_all();
                // A refused sign-in or a lost link leaves the tunnel up on the
                // server unless it is told. Nothing if it already ended.
                inner.link.close(Instant::now());
                datagrams.extend(inner.link.take_output());
            }
            (datagrams, delay, dead)
        };
        for datagram in datagrams.drain(..) {
            if let Err(error) = carrier.send(&datagram).await {
                tracing::debug!(%error, "VPN send failed");
            }
        }
        if let Some(why) = dead {
            carrier.close().await;
            if !up {
                let _ = state.send(Some(Err(why)));
            }
            return;
        }
        carrier.keepalive().await;
        tokio::select! {
            received = carrier.recv(&mut buf) => match received {
                Ok(n) => {
                    let mut inner = shared.inner.lock();
                    inner.receive(&buf[..n]);
                    if inner.link.is_confirmed() {
                        carrier.confirm_peer();
                    }
                    // Drain a burst before answering it.
                    for _ in 0..64 {
                        match carrier.try_recv(&mut buf) {
                            Some(Ok(n)) => {
                                inner.receive(&buf[..n]);
                                if inner.link.is_confirmed() {
                                    carrier.confirm_peer();
                                }
                            }
                            Some(Err(error)) => {
                                inner.ended_by(&error);
                                break;
                            }
                            None => break,
                        }
                    }
                }
                // An ICMP error for an earlier datagram; the timers decide.
                Err(error) => {
                    tracing::debug!(%error, "VPN receive failed");
                    shared.inner.lock().ended_by(&error);
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
            },
            _ = shared.wake.notified() => {}
            _ = tokio::time::sleep(delay.max(Duration::from_millis(1))) => {}
        }
    }
}

fn configure(iface: &mut Interface, lease: &Lease) {
    iface.update_ip_addrs(|addrs| {
        addrs.clear();
        let _ = addrs.push(IpCidr::new(IpAddress::Ipv4(lease.address), 32));
    });
    // Everything goes down the one link; the next hop is only a formality.
    let gateway = if lease.gateway.is_unspecified() {
        lease.address
    } else {
        lease.gateway
    };
    let _ = iface.routes_mut().add_default_ipv4_route(gateway);
}

fn v4(to: SocketAddr) -> io::Result<SocketAddrV4> {
    match to.ip().to_canonical() {
        std::net::IpAddr::V4(ip) => Ok(SocketAddrV4::new(ip, to.port())),
        std::net::IpAddr::V6(_) => Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "VPN 节点只支持 IPv4 目标",
        )),
    }
}

impl Session {
    /// Sign in over `carrier` and wait for an address.
    pub(crate) async fn connect(carrier: Carrier, user: &str, password: &str) -> Result<Arc<Self>> {
        let mut device = Queue::default();
        let iface = Interface::new(
            Config::new(HardwareAddress::Ip),
            &mut device,
            SmolInstant::from_millis(0),
        );
        let started = Instant::now();
        let shared = Arc::new(Shared {
            inner: Mutex::new(Inner {
                link: match &carrier {
                    Carrier::Udp(_) => Tunnel::L2tp(L2tp::new(started)),
                    Carrier::Pptp(_) => Tunnel::Direct,
                },
                encrypt: matches!(carrier, Carrier::Pptp(_)),
                ppp: None,
                device,
                iface,
                sockets: SocketSet::new(Vec::new()),
                closing: Vec::new(),
                port: 49_152,
                started,
                dead: None,
                abandoned: false,
            }),
            wake: Notify::new(),
        });
        let (state, mut watching) = watch::channel(None);
        tokio::spawn(drive(
            Arc::clone(&shared),
            carrier,
            user.to_owned(),
            password.to_owned(),
            state,
        ));
        // Hang up if the caller gives up while the server is still answering.
        let mut session = Self {
            shared,
            names: Mutex::default(),
            lease: Lease {
                address: Ipv4Addr::UNSPECIFIED,
                gateway: Ipv4Addr::UNSPECIFIED,
                dns: Vec::new(),
            },
        };
        let answer = tokio::time::timeout(CONNECT_TIMEOUT, watching.wait_for(Option::is_some))
            .await
            .map_err(|_| anyhow!("VPN 登录超时"))?
            .map_err(|_| anyhow!("VPN 连接中断"))?
            .clone();
        match answer {
            Some(Ok(lease)) => {
                session.lease = lease;
                Ok(Arc::new(session))
            }
            Some(Err(why)) => bail!(why),
            None => bail!("VPN 连接中断"),
        }
    }

    /// Sign out now, whatever still uses the link.
    pub(super) fn hang_up(&self) {
        self.shared.inner.lock().abandoned = true;
        self.shared.wake.notify_one();
    }

    pub(super) fn remembered(&self, host: &str) -> Option<Ipv4Addr> {
        let names = self.names.lock();
        let (at, ip) = names.get(host)?;
        (at.elapsed() < NAME_TTL).then_some(*ip)
    }

    pub(super) fn remember(&self, host: &str, ip: Ipv4Addr) {
        let mut names = self.names.lock();
        if names.len() >= NAMES {
            names.clear();
        }
        names.insert(host.to_owned(), (Instant::now(), ip));
    }

    pub(crate) fn lease(&self) -> &Lease {
        &self.lease
    }

    pub(crate) fn is_alive(&self) -> bool {
        self.shared.inner.lock().dead.is_none()
    }

    /// Open a TCP connection to `to` from the VPN address.
    pub(crate) async fn tcp_connect(self: &Arc<Self>, to: SocketAddr) -> io::Result<VpnStream> {
        let to = v4(to)?;
        let mut stream = {
            let mut inner = self.shared.inner.lock();
            inner.check_alive()?;
            let mut socket = tcp::Socket::new(
                tcp::SocketBuffer::new(vec![0; TCP_BUFFER]),
                tcp::SocketBuffer::new(vec![0; TCP_BUFFER]),
            );
            socket.set_nagle_enabled(false);
            socket.set_keep_alive(Some(smoltcp::time::Duration::from_secs(30)));
            socket.set_timeout(Some(smoltcp::time::Duration::from_secs(120)));
            socket.set_congestion_control(tcp::CongestionControl::None);
            let port = inner.local_port();
            let remote = IpEndpoint::new(IpAddress::Ipv4(*to.ip()), to.port());
            let Inner { iface, sockets, .. } = &mut *inner;
            socket
                .connect(iface.context(), remote, port)
                .map_err(|_| io::Error::from(io::ErrorKind::AddrNotAvailable))?;
            VpnStream {
                handle: sockets.add(socket),
                session: Arc::clone(self),
                local: SocketAddr::from((self.lease.address, port)),
            }
        };
        self.shared.wake.notify_one();
        let connected = poll_fn(|cx| stream.poll_connected(cx));
        tokio::time::timeout(TCP_CONNECT_TIMEOUT, connected)
            .await
            .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "经 VPN 连接超时"))??;
        Ok(stream)
    }

    /// A datagram socket on the VPN address.
    pub(crate) fn udp_bind(self: &Arc<Self>) -> io::Result<VpnUdp> {
        let mut inner = self.shared.inner.lock();
        inner.check_alive()?;
        let buffer = || {
            udp::PacketBuffer::new(
                vec![udp::PacketMetadata::EMPTY; UDP_PACKETS],
                vec![0; UDP_BUFFER],
            )
        };
        let mut socket = udp::Socket::new(buffer(), buffer());
        let port = inner.local_port();
        socket
            .bind(port)
            .map_err(|_| io::Error::from(io::ErrorKind::AddrInUse))?;
        Ok(VpnUdp {
            handle: inner.sockets.add(socket),
            session: Arc::clone(self),
        })
    }
}

/// A TCP connection through the VPN.
pub(crate) struct VpnStream {
    session: Arc<Session>,
    handle: SocketHandle,
    local: SocketAddr,
}

impl VpnStream {
    pub(crate) fn local_addr(&self) -> SocketAddr {
        self.local
    }

    fn poll_connected(&mut self, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let mut inner = self.session.shared.inner.lock();
        inner.check_alive()?;
        let socket = inner.sockets.get_mut::<tcp::Socket>(self.handle);
        match socket.state() {
            tcp::State::SynSent | tcp::State::SynReceived => {
                socket.register_send_waker(cx.waker());
                Poll::Pending
            }
            tcp::State::Closed => Poll::Ready(Err(io::ErrorKind::ConnectionRefused.into())),
            _ => Poll::Ready(Ok(())),
        }
    }
}

impl AsyncRead for VpnStream {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let mut inner = self.session.shared.inner.lock();
        inner.check_alive()?;
        let socket = inner.sockets.get_mut::<tcp::Socket>(self.handle);
        if socket.can_recv() {
            let n = socket
                .recv_slice(buf.initialize_unfilled())
                .map_err(|_| io::Error::from(io::ErrorKind::ConnectionReset))?;
            buf.advance(n);
            drop(inner);
            // The window opened again.
            self.session.shared.wake.notify_one();
            Poll::Ready(Ok(()))
        } else if socket.may_recv() {
            socket.register_recv_waker(cx.waker());
            Poll::Pending
        } else {
            Poll::Ready(Ok(()))
        }
    }
}

impl AsyncWrite for VpnStream {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        data: &[u8],
    ) -> Poll<io::Result<usize>> {
        let mut inner = self.session.shared.inner.lock();
        inner.check_alive()?;
        let socket = inner.sockets.get_mut::<tcp::Socket>(self.handle);
        if !socket.may_send() {
            return Poll::Ready(Err(io::ErrorKind::BrokenPipe.into()));
        }
        if !socket.can_send() {
            socket.register_send_waker(cx.waker());
            return Poll::Pending;
        }
        let n = socket
            .send_slice(data)
            .map_err(|_| io::Error::from(io::ErrorKind::BrokenPipe))?;
        drop(inner);
        self.session.shared.wake.notify_one();
        Poll::Ready(Ok(n))
    }

    fn poll_flush(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }

    fn poll_shutdown(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let mut inner = self.session.shared.inner.lock();
        inner.sockets.get_mut::<tcp::Socket>(self.handle).close();
        drop(inner);
        self.session.shared.wake.notify_one();
        Poll::Ready(Ok(()))
    }
}

impl Drop for VpnStream {
    fn drop(&mut self) {
        let mut inner = self.session.shared.inner.lock();
        let socket = inner.sockets.get_mut::<tcp::Socket>(self.handle);
        // Unread data means the other end must not think it arrived.
        if socket.can_recv() {
            socket.abort();
        } else {
            socket.close();
        }
        inner.closing.push(self.handle);
        drop(inner);
        self.session.shared.wake.notify_one();
    }
}

/// A UDP socket through the VPN.
pub(crate) struct VpnUdp {
    session: Arc<Session>,
    handle: SocketHandle,
}

impl VpnUdp {
    /// Queue a datagram. One that does not fit the queue is dropped, as on a
    /// busy link.
    pub(crate) fn send_to(&self, data: &[u8], to: SocketAddr) -> io::Result<()> {
        let to = v4(to)?;
        let mut inner = self.session.shared.inner.lock();
        inner.check_alive()?;
        let remote = IpEndpoint::new(IpAddress::Ipv4(*to.ip()), to.port());
        let _ = inner
            .sockets
            .get_mut::<udp::Socket>(self.handle)
            .send_slice(data, remote);
        drop(inner);
        self.session.shared.wake.notify_one();
        Ok(())
    }

    pub(crate) fn poll_recv_from(
        &self,
        cx: &mut Context<'_>,
        buf: &mut [u8],
    ) -> Poll<io::Result<(usize, SocketAddr)>> {
        let mut inner = self.session.shared.inner.lock();
        inner.check_alive()?;
        let socket = inner.sockets.get_mut::<udp::Socket>(self.handle);
        match socket.recv_slice(buf) {
            Ok((n, meta)) => {
                let IpAddress::Ipv4(ip) = meta.endpoint.addr else {
                    return Poll::Ready(Err(io::ErrorKind::InvalidData.into()));
                };
                Poll::Ready(Ok((n, SocketAddr::from((ip, meta.endpoint.port)))))
            }
            Err(udp::RecvError::Truncated) => Poll::Ready(Err(io::ErrorKind::InvalidData.into())),
            Err(udp::RecvError::Exhausted) => {
                socket.register_recv_waker(cx.waker());
                Poll::Pending
            }
        }
    }

    pub(crate) async fn recv_from(&self, buf: &mut [u8]) -> io::Result<(usize, SocketAddr)> {
        poll_fn(|cx| self.poll_recv_from(cx, buf)).await
    }
}

impl Drop for VpnUdp {
    fn drop(&mut self) {
        self.session.shared.inner.lock().sockets.remove(self.handle);
    }
}
