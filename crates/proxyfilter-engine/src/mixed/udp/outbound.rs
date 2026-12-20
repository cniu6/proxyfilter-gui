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
use tokio::net::{TcpStream, UdpSocket};
use tokio::time::{timeout, Instant};

pub(super) struct Flow {
    pub target: Target,
    pub action: RuleAction,
    pub expires: Instant,
    socket: UdpSocket,
    control: Option<TcpStream>,
    guard: Option<FlowGuard>,
}

impl Flow {
    pub async fn open(
        session: &Session,
        policy: &Policy,
        target: &Target,
        route: Route,
    ) -> Result<Self> {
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
            target,
            &route.outcome.action,
            route.node.as_ref(),
            route.outcome.via_nic.as_deref(),
            route.outcome.nic_missing_policy,
        )
        .await;
        let (socket, control) = match result {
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
            action: route.outcome.action,
            expires: start + policy.idle(),
            socket,
            control,
            guard: Some(guard),
        })
    }

    pub fn proxied(&self) -> bool {
        self.control.is_some()
    }

    pub async fn send(&self, raw: &[u8], payload: &[u8]) -> Result<()> {
        let rebuilt;
        let bytes = if self.proxied() {
            // A FakeIP destination was restored to a domain; send ATYP=DOMAIN
            // upstream instead of leaking the synthetic address from `raw`.
            if self.target.ip().is_none() && raw.get(3).is_some_and(|&atyp| atyp != 3) {
                let Some(mut hdr) = wire::target_header(&self.target) else {
                    anyhow::bail!("invalid SOCKS5 UDP domain target");
                };
                hdr.extend_from_slice(payload);
                rebuilt = hdr;
                rebuilt.as_slice()
            } else {
                raw
            }
        } else {
            payload
        };
        loop {
            self.socket.writable().await?;
            // The client branch may have won the receive race against a
            // simultaneous control EOF. Recheck before every write attempt,
            // including the first send after the ASSOCIATE handshake.
            if let Some(control) = &self.control {
                match control.try_read(&mut [0]) {
                    Err(e) if e.kind() == ErrorKind::WouldBlock => (),
                    Err(e) => return Err(e.into()),
                    Ok(_) => anyhow::bail!("SOCKS5 UDP control no longer valid"),
                }
            }
            match self.socket.try_send(bytes) {
                Err(e) if e.kind() == ErrorKind::WouldBlock => continue,
                result => ensure!(result? == bytes.len(), "partial UDP send"),
            }
            break;
        }
        if let Some(guard) = &self.guard {
            guard.add_bytes(payload.len() as u64, 0);
        }
        Ok(())
    }

    pub async fn respond(
        &self,
        listener: &UdpSocket,
        client: SocketAddr,
        raw: &[u8],
    ) -> Result<()> {
        let mut direct;
        let (frame, n) = if self.proxied() {
            let Some(reply) = Datagram::parse(raw) else {
                return Ok(());
            };
            if !self.target.accepts_reply(&reply.target) {
                return Ok(());
            }
            (raw, reply.payload.len())
        } else {
            direct = wire::header(self.socket.peer_addr()?);
            direct.extend_from_slice(raw);
            (direct.as_slice(), raw.len())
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
        }
        Ok(())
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
            if let Some(control) = &mut flow.control {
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
            let mut reply = ReadBuf::new(buf);
            if let Poll::Ready(read) = flow.socket.poll_recv(cx, &mut reply) {
                return Poll::Ready((i, read.map(|_| Some(reply.filled().len()))));
            }
        }
        Poll::Pending
    })
    .await
}
