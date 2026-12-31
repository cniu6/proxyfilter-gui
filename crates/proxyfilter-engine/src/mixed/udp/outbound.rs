//! A connected datagram socket filters unsolicited peers. For SOCKS5, keep
//! its TCP control alive for exactly the lifetime of this destination.
mod connect;

use super::policy::{Policy, Route};
use super::wire::{self, Datagram, Target};
use super::{Session, IO_TIMEOUT};
use crate::{mixed::Blocked, OutboundFiveTuple};
use anyhow::{ensure, Result};
use proxyfilter_core::{telemetry::FlowGuard, RuleAction, TransportProtocol};
use std::future::poll_fn;
use std::io::ErrorKind;
use std::net::SocketAddr;
use std::pin::Pin;
use std::task::Poll;
use tokio::io::{AsyncRead, ReadBuf};
use tokio::net::UdpSocket;
use tokio::time::{timeout, Instant};

pub(super) struct Flow {
    /// The destination as the client writes it.
    pub target: Target,
    /// What the proxy is asked for when the name inside the datagrams decided.
    named: Option<Target>,
    pub action: RuleAction,
    pub expires: Instant,
    socket: UdpSocket,
    relay: connect::Relay,
    /// Names the row from the datagrams, for a destination given by address.
    name: parking_lot::Mutex<crate::sniff::NameProbe>,
    guard: Option<FlowGuard>,
}

impl Flow {
    pub async fn open(
        session: &Session,
        policy: &Policy,
        target: &Target,
        route: Route,
    ) -> Result<Self> {
        let mut route = route;
        // A node with DNS of its own is asked for the address, not the name.
        if let Some(upstream) = route.node.as_ref() {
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
            if let Some(ip) = resolved {
                route.named = Some(Target {
                    host: ip.to_string(),
                    port,
                });
            }
        }
        let guard = session
            .published
            .ctx
            .telemetry
            .begin_flow(
                route.record,
                route.outcome.eval_ns,
                &route.outcome.action,
                policy.protection.handle_direct_connections,
            )
            .on_port(session.published.ctx.port.as_ref().map(|p| &p.meter));
        let start = Instant::now();
        let result = connect::open(
            session,
            policy,
            route.named.as_ref().unwrap_or(target),
            &route.outcome.action,
            route.node.as_ref(),
            route.outcome.via_nic.as_deref(),
            route.outcome.nic_missing_policy,
        )
        .await;
        let (socket, relay) = match result {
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
        guard.set_rtt_ms(start.elapsed().as_millis() as u32);
        Ok(Self {
            target: target.clone(),
            named: route.named,
            action: route.outcome.action,
            expires: Instant::now() + policy.idle(),
            socket,
            relay,
            name: parking_lot::Mutex::new(crate::sniff::NameProbe::new(&guard)),
            guard: Some(guard),
        })
    }

    /// The destination as the proxy knows it.
    fn upstream(&self) -> &Target {
        self.named.as_ref().unwrap_or(&self.target)
    }

    pub fn proxied(&self) -> bool {
        !matches!(self.relay, connect::Relay::Direct)
    }

    pub async fn send(&self, raw: &[u8], payload: &[u8]) -> Result<()> {
        let rebuilt;
        let sealed;
        let bytes = match &self.relay {
            connect::Relay::Direct => payload,
            connect::Relay::Socks5(_) => {
                // A FakeIP destination was restored to a domain; send ATYP=DOMAIN
                // upstream instead of leaking the synthetic address from `raw`.
                // The same goes for a name that was read from the datagrams.
                let target = self.upstream();
                // A node's own DNS answered for the client's name.
                if self.named.is_some()
                    || (target.ip().is_none() && raw.get(3).is_some_and(|&atyp| atyp != 3))
                {
                    let Some(mut hdr) = wire::target_header(target) else {
                        anyhow::bail!("invalid SOCKS5 UDP domain target");
                    };
                    hdr.extend_from_slice(payload);
                    rebuilt = hdr;
                    rebuilt.as_slice()
                } else {
                    raw
                }
            }
            connect::Relay::Shadowsocks(ss) => {
                let target = self.upstream();
                sealed = ss.seal(&target.host, target.port, payload)?;
                &sealed
            }
            connect::Relay::Chain(chain) => {
                let target = self.upstream();
                sealed = chain.seal(&target.host, target.port, payload)?;
                &sealed
            }
        };
        loop {
            self.socket.writable().await?;
            // The client branch may have won the receive race against a
            // simultaneous control EOF. Recheck before every write attempt,
            // including the first send after the ASSOCIATE handshake.
            if let connect::Relay::Socks5(control) = &self.relay {
                match control.try_read(&mut [0]) {
                    Err(e) if e.kind() == ErrorKind::WouldBlock => (),
                    Err(e) => return Err(e.into()),
                    Ok(_) => anyhow::bail!("SOCKS5 UDP control no longer valid"),
                }
            }
            if let connect::Relay::Chain(chain) = &self.relay {
                if poll_fn(|cx| Poll::Ready(chain.poll_closed(cx).is_ready())).await {
                    anyhow::bail!("SOCKS5 UDP control no longer valid");
                }
            }
            match self.socket.try_send(bytes) {
                Err(e) if e.kind() == ErrorKind::WouldBlock => continue,
                result => ensure!(result? == bytes.len(), "partial UDP send"),
            }
            break;
        }
        if let Some(guard) = &self.guard {
            self.name.lock().datagram(guard, payload);
            guard.add_bytes(payload.len() as u64, 0);
        }
        Ok(())
    }

    pub async fn respond(
        &self,
        listener: &UdpSocket,
        client: SocketAddr,
        raw: &[u8],
    ) -> Result<bool> {
        let mut owned;
        let (frame, n) = match &self.relay {
            connect::Relay::Socks5(_) => {
                let Some(reply) = Datagram::parse_raw(raw) else {
                    return Ok(false);
                };
                if !self.upstream().accepts_reply(&reply.target) {
                    return Ok(false);
                }
                let len = reply.payload.len();
                if self.named.is_some() {
                    // The client only knows the address it sent to, not the
                    // one the proxy found for the name.
                    let Some(hdr) = wire::target_header(&self.target) else {
                        return Ok(false);
                    };
                    owned = [&hdr, reply.payload].concat();
                    (owned.as_slice(), len)
                } else {
                    (raw, len)
                }
            }
            connect::Relay::Shadowsocks(_) | connect::Relay::Chain(_) => {
                let opened = match &self.relay {
                    connect::Relay::Shadowsocks(ss) => ss.open(raw),
                    connect::Relay::Chain(chain) => chain.open(raw),
                    _ => None,
                };
                let Some(((host, port), payload)) = opened else {
                    return Ok(false);
                };
                let target = Target { host, port };
                if !self.upstream().accepts_reply(&target) {
                    return Ok(false);
                }
                let source = if self.named.is_some() {
                    &self.target
                } else {
                    &target
                };
                let Some(mut hdr) = wire::target_header(source) else {
                    return Ok(false);
                };
                let len = payload.len();
                hdr.extend_from_slice(&payload);
                owned = hdr;
                (owned.as_slice(), len)
            }
            connect::Relay::Direct => {
                owned = wire::header(self.socket.peer_addr()?);
                owned.extend_from_slice(raw);
                (owned.as_slice(), raw.len())
            }
        };
        // Adding the SOCKS header can push a valid direct response beyond the
        // local UDP payload limit. Do not split it into unsupported fragments.
        let max = if client.is_ipv4() { 65_507 } else { 65_527 };
        if frame.len() <= max {
            let sent = timeout(IO_TIMEOUT, listener.send_to(frame, client)).await??;
            ensure!(sent == frame.len(), "partial UDP reply");
            if let Some(guard) = &self.guard {
                guard.add_bytes(0, n as u64);
            }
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

/// Poll a bounded list directly, with no detached receives or reply queues.
/// A TCP control event invalidates its matching relay before any more reads.
pub(super) async fn next_reply(
    flows: &mut [Flow],
    buf: &mut [u8],
) -> (usize, std::io::Result<Option<usize>>) {
    poll_fn(|cx| {
        for (i, flow) in flows.iter_mut().enumerate() {
            if let Some(guard) = &flow.guard {
                if guard.poll_aborted(cx).is_ready() {
                    return Poll::Ready((i, Ok(None)));
                }
            }
            if let connect::Relay::Socks5(control) = &mut flow.relay {
                let mut byte = [0];
                let mut probe = ReadBuf::new(&mut byte);
                if let Poll::Ready(read) = Pin::new(control).poll_read(cx, &mut probe) {
                    let result = match read {
                        Ok(()) if !probe.filled().is_empty() => Err(ErrorKind::InvalidData.into()),
                        _ => read.map(|_| None),
                    };
                    return Poll::Ready((i, result));
                }
            }
            if let connect::Relay::Chain(chain) = &flow.relay {
                if let Poll::Ready(closed) = chain.poll_closed(cx) {
                    return Poll::Ready((i, closed.map(|()| None)));
                }
            }
            let mut reply = ReadBuf::new(buf);
            if let Poll::Ready(read) = flow.socket.poll_recv(cx, &mut reply) {
                return Poll::Ready((i, read.map(|_| Some(reply.filled().len()))));
            }
        }
        Poll::Pending
    })
    .await
}
