//! RFC 1928 UDP ASSOCIATE. Only the TCP task owns the relay, its outbound
//! sockets and all upstream controls, so cancellation cannot leave a UDP task.
mod outbound;
mod policy;
#[cfg(test)]
mod tests;
pub(crate) mod wire;

use super::{socks, ClientProcess, Published};
use crate::sniff::{self, Found};
use anyhow::{ensure, Result};
use arc_swap::ArcSwap;
use outbound::{next_reply, Flow};
use policy::{Policy, Route};
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::AsyncReadExt;
use tokio::net::{TcpStream, UdpSocket};
use tokio::sync::Semaphore;
use tokio::task::JoinSet;
use tokio::time::{sleep_until, timeout, timeout_at, Instant};
use wire::Datagram;

const MAX_FLOWS: usize = 16;
/// Datagrams held for one destination while its upstream is still opening.
/// Later ones are dropped, as a full socket buffer would drop them.
const QUEUED_PER_TARGET: usize = 8;
const IO_TIMEOUT: Duration = Duration::from_secs(5);
const BUF_SIZE: usize = 65_536;
/// UDP associations across all Mixed ports; each relays up to `MAX_FLOWS`.
static ASSOCIATIONS: Semaphore = Semaphore::const_new(1024);

#[derive(Clone)]
struct Session {
    active: Arc<ArcSwap<Published>>,
    published: Arc<Published>,
    process: ClientProcess,
    listener: SocketAddr,
    relay: SocketAddr,
    client: SocketAddr,
}

/// Serve a single explicit SOCKS5 request. The client's TCP address is never
/// taken from the request. A zero UDP port is learned from the first valid frame.
pub(super) async fn associate(
    mut control: TcpStream,
    listener: SocketAddr,
    source_host: String,
    source_port: u16,
    active: Arc<ArcSwap<Published>>,
    process: ClientProcess,
) -> Result<()> {
    let bind_ip = control.local_addr()?.ip().to_canonical();
    let peer = control.peer_addr()?.ip().to_canonical();
    let source = source_host.parse::<IpAddr>().map(|ip| ip.to_canonical());
    if !super::port::permits(&active.load().ctx, listener, peer)
        || !source.is_ok_and(|ip| ip.is_unspecified() || ip == peer)
    {
        return reject(&mut control, 2).await;
    }
    let Ok(_slot) = ASSOCIATIONS.try_acquire() else {
        return reject(&mut control, 1).await;
    };
    let Ok(socket) = UdpSocket::bind((bind_ip, 0)).await else {
        return reject(&mut control, 1).await;
    };
    let relay = socket.local_addr()?;
    let mut session = Session {
        published: active.load_full(),
        active,
        process,
        listener,
        relay,
        client: SocketAddr::new(peer, source_port),
    };
    timeout(IO_TIMEOUT, socks::reply(&mut control, 0, Some(relay))).await??;
    let mut byte = [0];
    tokio::select! {
        biased;
        // EOF, read failure, or unexpected control data ends the association
        // even while an upstream handshake or name lookup is pending.
        result = control.read(&mut byte) => {
            ensure!(result? == 0, "unexpected data on UDP control stream");
            Ok(())
        }
        result = session.run(socket) => result,
    }
}

async fn reject(control: &mut TcpStream, status: u8) -> Result<()> {
    timeout(IO_TIMEOUT, socks::reply(control, status, None)).await?
}

/// Destinations whose upstream is still opening, with the datagrams that
/// arrived meanwhile.
#[derive(Default)]
struct Opening {
    tasks: JoinSet<(wire::Target, Result<Flow>)>,
    targets: Vec<(wire::Target, Vec<Vec<u8>>)>,
}

/// A destination given by address whose QUIC hello, which names the host, is
/// still incomplete although a domain rule may decide.
struct Hello {
    target: wire::Target,
    raws: Vec<Vec<u8>>,
    until: Instant,
}

fn quic_host(raws: &[Vec<u8>]) -> Found {
    let payloads: Vec<Vec<u8>> = raws
        .iter()
        .filter_map(|raw| Some(Datagram::parse(raw)?.payload.to_vec()))
        .collect();
    sniff::quic_host(&payloads)
}

impl Session {
    /// Choose the route of a new destination and open it in the background.
    /// `raws` are its datagrams so far, `in_use` the total destinations held.
    fn open(
        &self,
        policy: &Policy,
        mut raws: Vec<Vec<u8>>,
        announced: Option<&str>,
        in_use: usize,
        deadline: Instant,
        opening: &mut Opening,
    ) {
        let raw = raws.remove(0);
        let Some(frame) = Datagram::parse(&raw) else {
            return;
        };
        if in_use >= MAX_FLOWS {
            let preview = policy.preview_action(self, &frame.target, announced);
            policy.block(
                self,
                &frame.target,
                announced,
                (proxyfilter_core::RuleSource::UdpLimit, "UDP 目标数达到上限"),
                preview.eval_ns,
                &preview.action,
            );
            return;
        }
        let Some(route) = Route::select(self, policy, &frame, announced) else {
            return;
        };
        let target = frame.target.clone();
        let payload_offset = raw.len() - frame.payload.len();
        let session = self.clone();
        let policy = policy.clone();
        let limit = deadline.min(Instant::now() + IO_TIMEOUT);
        opening.targets.push((target.clone(), raws));
        opening.tasks.spawn(async move {
            let res = timeout_at(limit, async {
                let flow = Flow::open(&session, &policy, &target, route).await?;
                if !session.current(&policy) {
                    flow.fail();
                    return Err(anyhow::anyhow!("policy changed during UDP open"));
                }
                if let Err(e) = flow.send(&raw, &raw[payload_offset..]).await {
                    flow.fail();
                    return Err(e);
                }
                Ok(flow)
            })
            .await
            .map_err(|_| anyhow::anyhow!("UDP destination timed out"))
            .and_then(|r| r);
            (target, res)
        });
    }

    /// Send the datagrams that arrived for a destination while it was opening,
    /// in order, with the same DNS checks a cached flow applies. False means
    /// the flow failed and must not be kept.
    async fn flush_queued(&self, policy: &Policy, flow: &Flow, queued: &[Vec<u8>]) -> bool {
        for raw in queued {
            let Some(frame) = Datagram::parse(raw) else {
                continue;
            };
            if let Some(reason) = policy.dns_check(self, &frame, flow.proxied()) {
                policy.block(
                    self,
                    &frame.target,
                    None,
                    policy::guard_reason(reason),
                    0,
                    &flow.action,
                );
                continue;
            }
            match timeout(IO_TIMEOUT, flow.send(raw, frame.payload)).await {
                Ok(Ok(())) => {}
                Ok(Err(error)) => {
                    tracing::debug!(%error, "UDP destination failed");
                    return false;
                }
                Err(_) => {
                    tracing::debug!("UDP destination timed out");
                    return false;
                }
            }
        }
        true
    }

    fn current(&self, policy: &Policy) -> bool {
        Arc::ptr_eq(&self.published, &self.active.load()) && policy.current(&self.published.ctx)
    }

    async fn run(&mut self, socket: UdpSocket) -> Result<()> {
        let mut policy = Policy::load(&self.published.ctx);
        let mut deadline = Instant::now() + policy.idle();
        let mut flows = Vec::<Flow>::new();
        let mut opening = Opening::default();
        let mut hellos = Vec::<Hello>::new();
        let mut incoming = vec![0; BUF_SIZE];
        let mut reply = vec![0; BUF_SIZE];
        loop {
            let now = Instant::now();
            if now >= deadline {
                return Ok(());
            }
            flows.retain(|f| f.expires > now);
            if !hellos.is_empty() && !self.current(&policy) {
                flows.clear();
                opening = Opening::default();
                self.published = self.active.load_full();
                policy = Policy::load(&self.published.ctx);
            }
            while let Some(at) = hellos.iter().position(|h| h.until <= now) {
                // The rest never came: decide by address.
                let late = hellos.swap_remove(at);
                let in_use = flows.len() + opening.targets.len() + hellos.len();
                self.open(&policy, late.raws, None, in_use, deadline, &mut opening);
            }
            let wake = flows
                .iter()
                .map(|f| f.expires)
                .chain(hellos.iter().map(|h| h.until))
                .fold(deadline, Instant::min);
            tokio::select! {
                _ = sleep_until(wake) => continue,
                Some(joined) = opening.tasks.join_next(), if !opening.tasks.is_empty() => {
                    if let Ok((target, opened)) = joined {
                        let queued = opening
                            .targets
                            .iter()
                            .position(|(t, _)| *t == target)
                            .map(|i| opening.targets.swap_remove(i).1)
                            .unwrap_or_default();
                        match opened {
                            Ok(mut flow) if self.current(&policy) && flows.len() < MAX_FLOWS => {
                                if self.flush_queued(&policy, &flow, &queued).await {
                                    flow.expires = Instant::now() + policy.idle();
                                    flows.push(flow);
                                    deadline = Instant::now() + policy.idle();
                                } else {
                                    flow.fail();
                                }
                            }
                            Ok(flow) => flow.fail(),
                            Err(error) => tracing::debug!(%error, "UDP destination failed"),
                        }
                    }
                }
                event = next_reply(&mut flows, &mut reply) => {
                    let (index, read) = event;
                    // Keep a busy socket from starving later entries.
                    let mut flow = flows.remove(index);
                    match read {
                        Ok(Some(size)) if self.current(&policy) => {
                            match flow.respond(&socket, self.client, &reply[..size]).await {
                                Ok(delivered) => {
                                    if delivered {
                                        let next_idle = Instant::now() + policy.idle();
                                        flow.expires = next_idle;
                                        deadline = next_idle;
                                    }
                                    flows.push(flow);
                                }
                                Err(error) => {
                                    tracing::debug!(%error, "UDP response failed");
                                    flow.fail();
                                }
                            }
                        }
                        Ok(Some(_)) => {
                            drop(flow);
                            flows.clear();
                            opening = Opening::default();
                            hellos.clear();
                            self.published = self.active.load_full();
                            policy = Policy::load(&self.published.ctx);
                        }
                        Ok(None) => (),
                        Err(_) => flow.fail(),
                    }
                }
                received = socket.recv_from(&mut incoming) => {
                    let (n, src) = received?;
                    if src.ip().to_canonical() != self.client.ip() || src.port() == 0
                        || (self.client.port() != 0 && src.port() != self.client.port()) {
                        continue;
                    }
                    let raw = &incoming[..n];
                    let Some(frame) = Datagram::parse(raw) else { continue };
                    self.client.set_port(src.port());
                    let now = Instant::now();
                    flows.retain(|f| f.expires > now);
                    if !self.current(&policy) {
                        flows.clear();
                        opening = Opening::default();
                        hellos.clear();
                        self.published = self.active.load_full();
                        policy = Policy::load(&self.published.ctx);
                    }
                    if let Some(index) = flows.iter().position(|f| f.target == frame.target) {
                        let cached = &flows[index];
                        if let Some(reason) = policy.dns_check(self, &frame, cached.proxied()) {
                            policy.block(
                                self,
                                &frame.target,
                                None,
                                policy::guard_reason(reason),
                                0,
                                &cached.action,
                            );
                            continue;
                        }
                        let mut flow = flows.swap_remove(index);
                        let limit = deadline.min(Instant::now() + IO_TIMEOUT);
                        match timeout_at(limit, flow.send(raw, frame.payload)).await {
                            Ok(Ok(())) => {
                                flow.expires = Instant::now() + policy.idle();
                                flows.push(flow);
                                deadline = Instant::now() + policy.idle();
                            }
                            Ok(Err(error)) => {
                                flow.fail();
                                tracing::debug!(%error, "UDP destination failed");
                            }
                            Err(_) => {
                                flow.fail();
                                tracing::debug!("UDP destination timed out");
                            }
                        }
                        continue;
                    }
                    if let Some((_, queued)) = opening
                        .targets
                        .iter_mut()
                        .find(|(t, _)| *t == frame.target)
                    {
                        if queued.len() < QUEUED_PER_TARGET {
                            queued.push(raw.to_vec());
                        }
                        continue;
                    }
                    let waiting = hellos.iter().position(|h| h.target == frame.target);
                    let mut announced = None;
                    let mut raws = Vec::new();
                    if waiting.is_some() || policy.wants_host(self, &frame.target) {
                        let first = waiting.map(|at| hellos.swap_remove(at));
                        let until = first
                            .as_ref()
                            .map_or_else(|| Instant::now() + sniff::QUIC_WAIT, |h| h.until);
                        raws = first.map(|h| h.raws).unwrap_or_default();
                        raws.push(raw.to_vec());
                        match quic_host(&raws) {
                            Found::More if raws.len() < QUEUED_PER_TARGET
                                && flows.len() + opening.targets.len() + hellos.len() < MAX_FLOWS =>
                            {
                                let target = frame.target.clone();
                                hellos.push(Hello { target, raws, until });
                                continue;
                            }
                            found => announced = found.host(),
                        }
                    }
                    if raws.is_empty() {
                        raws.push(raw.to_vec());
                    }
                    let in_use = flows.len() + opening.targets.len() + hellos.len();
                    self.open(&policy, raws, announced.as_deref(), in_use, deadline, &mut opening);
                }
            }
        }
    }
}
