//! Direct flows use connected datagram sockets to reject unsolicited peers.
//! Proxied flows share one upstream `ProxyTransport` per `(node, nic, endpoint)`
//! within a client session to provide Full-Cone EIM + EIF while keeping per-target
//! policy enforcement and `FlowGuard` accounting.
mod connect;

use super::policy::{FlowFingerprint, Policy, ProxyTransportKey, Route};
use super::wire::{self, Datagram, Target};
use super::{Session, IO_TIMEOUT};
use crate::udp_socket::is_transient_udp_error;
use crate::{mixed::Blocked, OutboundFiveTuple};
use anyhow::{ensure, Result};
use proxyfilter_core::{telemetry::FlowGuard, RuleAction, TransportProtocol};
use std::future::poll_fn;
use std::io::ErrorKind;
use std::net::{IpAddr, SocketAddr};
use std::pin::Pin;
use std::task::{Context, Poll};
use tokio::io::{AsyncRead, ReadBuf};
use tokio::net::UdpSocket;
use tokio::time::{timeout, Instant};

pub(super) struct ProxyTransport {
    pub id: u64,
    pub key: ProxyTransportKey,
    pub upstream_ip: IpAddr,
    pub relay_addr: SocketAddr,
    /// `None` for a relay inside a VPN link.
    socket: Option<UdpSocket>,
    relay: connect::ProxyRelay,
}

impl ProxyTransport {
    /// Open a shared SOCKS5 `UDP ASSOCIATE` or Shadowsocks UDP relay for `route`.
    pub async fn open(
        id: u64,
        session: &Session,
        policy: &Policy,
        target: &Target,
        route: &Route,
    ) -> Result<Self> {
        let Some(upstream) = route.node.as_ref() else {
            anyhow::bail!("proxied UDP transport requires a proxy node");
        };
        let Some(key) = route.transport_key.clone() else {
            anyhow::bail!("proxied UDP transport requires a transport key");
        };
        let opened = connect::open_proxy(
            session,
            policy,
            route.named.as_ref().unwrap_or(target),
            upstream,
            route.outcome.via_nic.as_deref(),
            route.outcome.nic_missing_policy,
        )
        .await?;
        if let Some(socket) = &opened.socket {
            session
                .published
                .ctx
                .loop_guard
                .register_outbound_socket(OutboundFiveTuple {
                    proto: TransportProtocol::Udp,
                    local: socket.local_addr()?,
                    remote: socket.peer_addr()?,
                });
        }
        Ok(Self {
            id,
            key,
            upstream_ip: opened.upstream_ip,
            relay_addr: opened.relay_addr,
            socket: opened.socket,
            relay: opened.relay,
        })
    }

    /// The next datagram from the relay, as `respond` reads it.
    fn poll_reply(&self, cx: &mut Context<'_>, buf: &mut [u8]) -> Poll<std::io::Result<usize>> {
        if let connect::ProxyRelay::Vpn(relay) = &self.relay {
            return relay.poll_recv_framed(cx, buf);
        }
        let Some(socket) = &self.socket else {
            return Poll::Ready(Err(ErrorKind::NotConnected.into()));
        };
        let mut reply = ReadBuf::new(buf);
        std::task::ready!(socket.poll_recv(cx, &mut reply))?;
        Poll::Ready(Ok(reply.filled().len()))
    }

    /// Re-verify per-target IPv6 leak and upstream loop constraints when a new
    /// destination attaches to an already-open shared transport.
    pub fn check_target(&self, session: &Session, policy: &Policy, target: &Target) -> Result<()> {
        if policy.blocks_ipv6(target, self.upstream_ip) {
            return Err(Blocked("UDP destination rejected after resolution").into());
        }
        connect::check_proxy_target(session, target, self.relay_addr)?;
        Ok(())
    }

    pub async fn send(&self, flow: &Flow, raw: &[u8], payload: &[u8]) -> Result<()> {
        if let connect::ProxyRelay::Vpn(relay) = &self.relay {
            let target = flow.upstream();
            relay.send_to(&target.host, target.port, payload).await?;
            flow.record_sent(payload);
            return Ok(());
        }
        let Some(socket) = &self.socket else {
            anyhow::bail!("UDP relay has no socket");
        };
        let rebuilt;
        let sealed;
        let bytes = match &self.relay {
            connect::ProxyRelay::Socks5(_) => {
                // Re-encode when the proxy uses a different target (FakeIP domain,
                // sniffed SNI, node-resolved DNS) or when the client sent a
                // non-canonical ATYP=4 ::ffff:a.b.c.d frame.
                let target = flow.upstream();
                if flow.named.is_some() || wire::needs_canonical_header(raw, target) {
                    let Some(mut hdr) = wire::target_header(target) else {
                        anyhow::bail!("invalid SOCKS5 UDP target");
                    };
                    hdr.extend_from_slice(payload);
                    rebuilt = hdr;
                    rebuilt.as_slice()
                } else {
                    raw
                }
            }
            connect::ProxyRelay::Shadowsocks(ss) => {
                let target = flow.upstream();
                sealed = ss.seal(&target.host, target.port, payload)?;
                &sealed
            }
            connect::ProxyRelay::Chain(chain) => {
                let target = flow.upstream();
                sealed = chain.seal(&target.host, target.port, payload)?;
                &sealed
            }
            connect::ProxyRelay::Vpn(_) => anyhow::bail!("VPN datagrams were already sent"),
        };
        loop {
            socket.writable().await?;
            // The client branch may have won the receive race against a
            // simultaneous control EOF. Recheck before every write attempt,
            // including the first send after the ASSOCIATE handshake.
            if let connect::ProxyRelay::Socks5(control) = &self.relay {
                match control.try_read(&mut [0]) {
                    Err(e) if e.kind() == ErrorKind::WouldBlock => (),
                    Err(e) => return Err(e.into()),
                    Ok(_) => anyhow::bail!("SOCKS5 UDP control no longer valid"),
                }
            }
            if let connect::ProxyRelay::Chain(chain) = &self.relay {
                if poll_fn(|cx| Poll::Ready(chain.poll_closed(cx).is_ready())).await {
                    anyhow::bail!("SOCKS5 UDP control no longer valid");
                }
            }
            match socket.try_send(bytes) {
                Err(e) if e.kind() == ErrorKind::WouldBlock => continue,
                Err(e) if is_transient_udp_error(&e) => {
                    tracing::debug!(error = %e, "ignoring transient proxied UDP send error");
                    return Ok(());
                }
                result => ensure!(result? == bytes.len(), "partial UDP send"),
            }
            break;
        }
        flow.record_sent(payload);
        Ok(())
    }

    /// Decode an upstream datagram from this shared transport, match it to an
    /// active attached flow or admit it via Full-Cone EIF safety checks, and
    /// forward it to `client`.
    #[allow(clippy::too_many_arguments)]
    pub async fn respond(
        &self,
        listener: &UdpSocket,
        client: SocketAddr,
        raw: &[u8],
        session: &Session,
        policy: &Policy,
        flows: &mut [Flow],
        next_idle: Instant,
    ) -> Result<bool> {
        let owned;
        match &self.relay {
            connect::ProxyRelay::Socks5(_) | connect::ProxyRelay::Vpn(_) => {
                let Some(reply) = Datagram::parse_raw(raw) else {
                    return Ok(false);
                };
                let payload_len = reply.payload.len();
                let matched = if let Some(idx) = self.match_flow_exact(flows, &reply.target) {
                    Some(idx)
                } else if let Some(idx) = self.match_flow_named_fallback(flows, &reply.target) {
                    // Domain-to-IP fallback must not bypass safety or explicit Block checks
                    // for an unsolicited reply that happens to share the same port.
                    if !policy.permits_named_reply(
                        session,
                        &reply.target,
                        self.upstream_ip,
                        flows[idx].fingerprint.is_quic,
                    ) {
                        return Ok(false);
                    }
                    Some(idx)
                } else {
                    None
                };
                if let Some(idx) = matched {
                    let frame = if flows[idx].named.is_some() {
                        // The client only knows the address it sent to, not the
                        // one the proxy found for the name.
                        let Some(hdr) = wire::target_header(&flows[idx].target) else {
                            return Ok(false);
                        };
                        owned = [&hdr, reply.payload].concat();
                        owned.as_slice()
                    } else if wire::needs_canonical_header(raw, &reply.target) {
                        let Some(hdr) = wire::target_header(&reply.target) else {
                            return Ok(false);
                        };
                        owned = [&hdr, reply.payload].concat();
                        owned.as_slice()
                    } else {
                        raw
                    };
                    if send_to_client(listener, client, frame).await? {
                        flows[idx].record_received(payload_len);
                        flows[idx].expires = next_idle;
                        return Ok(true);
                    }
                    return Ok(false);
                }
                // Unsolicited third-party peer reply (Full-Cone EIF).
                if !policy.permits_eif_reply(session, &reply.target, self.upstream_ip) {
                    return Ok(false);
                }
                let frame = if wire::needs_canonical_header(raw, &reply.target) {
                    let Some(hdr) = wire::target_header(&reply.target) else {
                        return Ok(false);
                    };
                    owned = [&hdr, reply.payload].concat();
                    owned.as_slice()
                } else {
                    raw
                };
                if send_to_client(listener, client, frame).await? {
                    if let Some(idx) = self.primary_flow(flows) {
                        flows[idx].record_received(payload_len);
                        flows[idx].expires = next_idle;
                    }
                    return Ok(true);
                }
                Ok(false)
            }
            connect::ProxyRelay::Shadowsocks(_) | connect::ProxyRelay::Chain(_) => {
                let opened = match &self.relay {
                    connect::ProxyRelay::Shadowsocks(ss) => ss.open(raw),
                    connect::ProxyRelay::Chain(chain) => chain.open(raw),
                    connect::ProxyRelay::Socks5(_) | connect::ProxyRelay::Vpn(_) => None,
                };
                let Some(((host, port), payload)) = opened else {
                    return Ok(false);
                };
                let reply_target = Target { host, port };
                let payload_len = payload.len();
                let matched = if let Some(idx) = self.match_flow_exact(flows, &reply_target) {
                    Some(idx)
                } else if let Some(idx) = self.match_flow_named_fallback(flows, &reply_target) {
                    if !policy.permits_named_reply(
                        session,
                        &reply_target,
                        self.upstream_ip,
                        flows[idx].fingerprint.is_quic,
                    ) {
                        return Ok(false);
                    }
                    Some(idx)
                } else {
                    None
                };
                if let Some(idx) = matched {
                    let source = if flows[idx].named.is_some() {
                        &flows[idx].target
                    } else {
                        &reply_target
                    };
                    let Some(mut hdr) = wire::target_header(source) else {
                        return Ok(false);
                    };
                    hdr.extend_from_slice(&payload);
                    owned = hdr;
                    if send_to_client(listener, client, &owned).await? {
                        flows[idx].record_received(payload_len);
                        flows[idx].expires = next_idle;
                        return Ok(true);
                    }
                    return Ok(false);
                }
                if !policy.permits_eif_reply(session, &reply_target, self.upstream_ip) {
                    return Ok(false);
                }
                let Some(mut hdr) = wire::target_header(&reply_target) else {
                    return Ok(false);
                };
                hdr.extend_from_slice(&payload);
                owned = hdr;
                if send_to_client(listener, client, &owned).await? {
                    if let Some(idx) = self.primary_flow(flows) {
                        flows[idx].record_received(payload_len);
                        flows[idx].expires = next_idle;
                    }
                    return Ok(true);
                }
                Ok(false)
            }
        }
    }

    fn match_flow_exact(&self, flows: &[Flow], reply_target: &Target) -> Option<usize> {
        flows
            .iter()
            .position(|f| f.transport_id() == Some(self.id) && f.upstream() == reply_target)
    }

    /// Only rewrite a reply's source back to a domain flow when there is a
    /// single unambiguous named flow on this transport for that port.
    fn match_flow_named_fallback(&self, flows: &[Flow], reply_target: &Target) -> Option<usize> {
        let mut found: Option<usize> = None;
        for (i, f) in flows.iter().enumerate() {
            if f.transport_id() == Some(self.id) && f.upstream().accepts_reply(reply_target) {
                if found.is_some() {
                    return None;
                }
                found = Some(i);
            }
        }
        found
    }

    fn primary_flow(&self, flows: &[Flow]) -> Option<usize> {
        flows
            .iter()
            .enumerate()
            .filter(|(_, f)| f.transport_id() == Some(self.id))
            .max_by_key(|(_, f)| f.expires)
            .map(|(i, _)| i)
    }
}

enum FlowBackend {
    Direct(UdpSocket),
    Proxied { transport_id: u64 },
}

pub(super) struct Flow {
    /// The destination as the client writes it.
    pub target: Target,
    /// What the proxy is asked for when the name inside the datagrams decided
    /// or when the node's own DNS resolved the destination.
    named: Option<Target>,
    /// Sniffed QUIC host name (if any) used for hot-reload revalidation.
    pub announced: Option<String>,
    /// Resolved remote peer IP (Direct) or upstream proxy IP (Proxied).
    pub resolved_ip: IpAddr,
    pub action: RuleAction,
    pub fingerprint: FlowFingerprint,
    pub expires: Instant,
    backend: FlowBackend,
    /// Names the row from the datagrams, for a destination given by address.
    name: parking_lot::Mutex<crate::sniff::NameProbe>,
    guard: Option<FlowGuard>,
}

impl Flow {
    /// Open a direct connected UDP flow to `target`.
    pub async fn open_direct(
        session: &Session,
        policy: &Policy,
        target: &Target,
        route: Route,
    ) -> Result<Self> {
        let guard = begin_flow_guard(session, policy, &route);
        let start = Instant::now();
        let result = connect::open_direct(
            session,
            policy,
            target,
            &route.outcome.action,
            route.outcome.nic_missing_policy,
        )
        .await;
        let (socket, direct) = match result {
            Err(error) if error.is::<Blocked>() => {
                guard.block();
                return Err(error);
            }
            other => other?,
        };
        session
            .published
            .ctx
            .loop_guard
            .register_outbound_socket(OutboundFiveTuple {
                proto: TransportProtocol::Udp,
                local: socket.local_addr()?,
                remote: socket.peer_addr()?,
            });
        guard.set_rtt_ms(start.elapsed().as_millis().min(u32::MAX as u128) as u32);
        Ok(Self {
            target: target.clone(),
            named: route.named,
            announced: route.announced,
            resolved_ip: direct.ip(),
            action: route.outcome.action,
            fingerprint: route.fingerprint,
            expires: Instant::now() + policy.idle(),
            backend: FlowBackend::Direct(socket),
            name: parking_lot::Mutex::new(crate::sniff::NameProbe::new(&guard)),
            guard: Some(guard),
        })
    }

    /// Resolve a target through the proxy node's own DNS when configured.
    pub async fn resolve_node_dns(
        session: &Session,
        policy: &Policy,
        target: &Target,
        route: &Route,
    ) -> Result<Option<Target>> {
        let Some(upstream) = route.node.as_ref() else {
            return Ok(None);
        };
        // The exit node's DNS answers for the destination.
        if upstream.exit.dns.is_empty() {
            return Ok(None);
        }
        let asked = route.named.as_ref().unwrap_or(target);
        let port = asked.port;
        let resolved = connect::through_node(
            session,
            policy,
            asked,
            upstream,
            route.outcome.via_nic.as_deref(),
            route.outcome.nic_missing_policy,
        )
        .await?;
        Ok(resolved.map(|ip| Target {
            host: ip.to_string(),
            port,
        }))
    }

    /// Attach a logical proxied destination to an already-open shared
    /// `ProxyTransport`, registering its own `FlowGuard`.
    pub fn attach_proxied(
        session: &Session,
        policy: &Policy,
        target: &Target,
        route: Route,
        resolved_named: Option<Target>,
        transport: &ProxyTransport,
        opened_at: Instant,
    ) -> Result<Self> {
        let guard = begin_flow_guard(session, policy, &route);
        let upstream_target = resolved_named
            .as_ref()
            .or(route.named.as_ref())
            .unwrap_or(target);
        if let Err(error) = transport.check_target(session, policy, upstream_target) {
            if error.is::<Blocked>() {
                guard.block();
            } else {
                guard.fail();
            }
            return Err(error);
        }
        guard.set_rtt_ms(opened_at.elapsed().as_millis().min(u32::MAX as u128) as u32);
        Ok(Self {
            target: target.clone(),
            named: resolved_named.or(route.named),
            announced: route.announced,
            resolved_ip: transport.upstream_ip,
            action: route.outcome.action,
            fingerprint: route.fingerprint,
            expires: Instant::now() + policy.idle(),
            backend: FlowBackend::Proxied {
                transport_id: transport.id,
            },
            name: parking_lot::Mutex::new(crate::sniff::NameProbe::new(&guard)),
            guard: Some(guard),
        })
    }

    /// Record a failed or blocked proxied open attempt for a queued route.
    pub fn record_open_error(session: &Session, policy: &Policy, route: Route, blocked: bool) {
        let guard = begin_flow_guard(session, policy, &route);
        if blocked {
            guard.block();
        } else {
            guard.fail();
        }
    }

    /// The destination as the proxy knows it.
    pub fn upstream(&self) -> &Target {
        self.named.as_ref().unwrap_or(&self.target)
    }

    pub fn proxied(&self) -> bool {
        matches!(self.backend, FlowBackend::Proxied { .. })
    }

    pub fn transport_id(&self) -> Option<u64> {
        match self.backend {
            FlowBackend::Direct(_) => None,
            FlowBackend::Proxied { transport_id } => Some(transport_id),
        }
    }

    fn record_sent(&self, payload: &[u8]) {
        if let Some(guard) = &self.guard {
            self.name.lock().datagram(guard, payload);
            guard.add_bytes(payload.len() as u64, 0);
        }
    }

    fn record_received(&self, len: usize) {
        if let Some(guard) = &self.guard {
            guard.add_bytes(0, len as u64);
        }
    }

    pub async fn send_direct(&self, payload: &[u8]) -> Result<()> {
        let FlowBackend::Direct(socket) = &self.backend else {
            anyhow::bail!("direct send called on proxied flow");
        };
        loop {
            socket.writable().await?;
            match socket.try_send(payload) {
                Err(e) if e.kind() == ErrorKind::WouldBlock => continue,
                Err(e) if is_transient_udp_error(&e) => {
                    tracing::debug!(error = %e, "ignoring transient direct UDP send error");
                    return Ok(());
                }
                result => ensure!(result? == payload.len(), "partial UDP send"),
            }
            break;
        }
        self.record_sent(payload);
        Ok(())
    }

    pub async fn respond_direct(
        &self,
        listener: &UdpSocket,
        client: SocketAddr,
        raw: &[u8],
    ) -> Result<bool> {
        let FlowBackend::Direct(socket) = &self.backend else {
            return Ok(false);
        };
        let mut owned = wire::header(socket.peer_addr()?);
        owned.extend_from_slice(raw);
        if send_to_client(listener, client, &owned).await? {
            self.record_received(raw.len());
            return Ok(true);
        }
        Ok(false)
    }

    pub fn fail(mut self) {
        if let Some(guard) = self.guard.take() {
            guard.fail();
        }
    }
}

impl Drop for Flow {
    fn drop(&mut self) {
        // Expiration, revocation, client EOF and graceful engine cancellation
        // release the NAT entry without inventing a transfer error.
        if let Some(guard) = self.guard.take() {
            guard.close();
        }
    }
}

fn begin_flow_guard(session: &Session, policy: &Policy, route: &Route) -> FlowGuard {
    session
        .published
        .ctx
        .telemetry
        .begin_flow(
            route.record.clone(),
            route.outcome.eval_ns,
            &route.outcome.action,
            policy.protection.handle_direct_connections,
        )
        .on_port(session.published.ctx.port.as_ref().map(|p| &p.meter))
}

async fn send_to_client(listener: &UdpSocket, client: SocketAddr, frame: &[u8]) -> Result<bool> {
    // Adding the SOCKS header can push a valid direct response beyond the
    // local UDP payload limit. Do not split it into unsupported fragments.
    let max = if client.is_ipv4() { 65_507 } else { 65_527 };
    if frame.len() > max {
        return Ok(false);
    }
    match timeout(IO_TIMEOUT, listener.send_to(frame, client)).await {
        Ok(Ok(sent)) => {
            ensure!(sent == frame.len(), "partial UDP reply");
            Ok(true)
        }
        Ok(Err(err)) if is_transient_udp_error(&err) => {
            tracing::debug!(%err, "ignoring transient UDP reply send error");
            Ok(false)
        }
        Ok(Err(err)) => Err(err.into()),
        Err(elapsed) => Err(elapsed.into()),
    }
}

pub(super) enum ReplyEvent {
    Direct {
        index: usize,
        read: std::io::Result<Option<usize>>,
    },
    FlowAborted {
        index: usize,
    },
    Transport {
        id: u64,
        read: std::io::Result<Option<usize>>,
    },
}

/// Poll direct flows, abort signals, and shared proxied transports directly
/// with no detached receive tasks or unbounded reply queues.
pub(super) async fn next_event(
    flows: &mut [Flow],
    transports: &mut [ProxyTransport],
    buf: &mut [u8],
) -> ReplyEvent {
    poll_fn(|cx| {
        for (i, flow) in flows.iter_mut().enumerate() {
            if let Some(guard) = &flow.guard {
                if guard.poll_aborted(cx).is_ready() {
                    return Poll::Ready(match flow.backend {
                        FlowBackend::Direct(_) => ReplyEvent::Direct {
                            index: i,
                            read: Ok(None),
                        },
                        FlowBackend::Proxied { .. } => ReplyEvent::FlowAborted { index: i },
                    });
                }
            }
            if let FlowBackend::Direct(socket) = &flow.backend {
                let mut reply = ReadBuf::new(buf);
                if let Poll::Ready(read) = socket.poll_recv(cx, &mut reply) {
                    return Poll::Ready(ReplyEvent::Direct {
                        index: i,
                        read: read.map(|_| Some(reply.filled().len())),
                    });
                }
            }
        }
        for transport in transports.iter_mut() {
            if let connect::ProxyRelay::Socks5(control) = &mut transport.relay {
                let mut byte = [0];
                let mut probe = ReadBuf::new(&mut byte);
                if let Poll::Ready(read) = Pin::new(control).poll_read(cx, &mut probe) {
                    let result = match read {
                        Ok(()) if !probe.filled().is_empty() => Err(ErrorKind::InvalidData.into()),
                        _ => read.map(|_| None),
                    };
                    return Poll::Ready(ReplyEvent::Transport {
                        id: transport.id,
                        read: result,
                    });
                }
            }
            if let connect::ProxyRelay::Chain(chain) = &transport.relay {
                if let Poll::Ready(closed) = chain.poll_closed(cx) {
                    return Poll::Ready(ReplyEvent::Transport {
                        id: transport.id,
                        read: closed.map(|()| None),
                    });
                }
            }
            if let Poll::Ready(read) = transport.poll_reply(cx, buf) {
                return Poll::Ready(ReplyEvent::Transport {
                    id: transport.id,
                    read: read.map(Some),
                });
            }
        }
        Poll::Pending
    })
    .await
}
