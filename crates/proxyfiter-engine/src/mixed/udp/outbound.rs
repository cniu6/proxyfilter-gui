//! A connected datagram socket filters unsolicited peers. For SOCKS5, keep
//! its TCP control alive for exactly the lifetime of this destination.
mod connect;

use super::policy::{Policy, Route};
use super::wire::{self, Datagram, Target};
use super::{Session, IO_TIMEOUT};
use anyhow::{ensure, Result};
use proxyfiter_core::telemetry::FlowGuard;
use std::future::poll_fn;
use std::net::SocketAddr;
use std::pin::Pin;
use std::task::Poll;
use tokio::io::{AsyncRead, ReadBuf};
use tokio::net::{TcpStream, UdpSocket};
use tokio::time::{timeout, Instant};

pub(super) struct Flow {
    pub target: Target,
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
        let guard = session.ctx.telemetry.begin_flow(
            route.record,
            route.outcome.eval_ns,
            &route.outcome.action,
            policy.protection.handle_direct_connections,
        );
        let start = Instant::now();
        let (socket, control) = connect::open(
            session,
            policy,
            target,
            &route.outcome.action,
            route.node.as_ref(),
        )
        .await?;
        guard.set_rtt_ms(start.elapsed().as_millis() as u32);
        Ok(Self {
            target: target.clone(),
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
        let bytes = if self.proxied() { raw } else { payload };
        ensure!(
            self.socket.send(bytes).await? == bytes.len(),
            "partial UDP send"
        );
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
                    return Poll::Ready((i, read.map(|_| None)));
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
