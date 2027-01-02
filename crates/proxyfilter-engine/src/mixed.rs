//! Explicit local proxy only. No transparent interception or system settings.

mod dial;
mod http;
mod lifecycle;
pub(crate) mod node_tunnel;
pub use node_tunnel::{route_tunnel, vpn_sign_in, vpn_tunnel};
mod port;
pub use port::PortBinding;
mod protocol;
pub(crate) mod socks;
mod tcp;
pub(crate) mod udp;

pub use lifecycle::MixedInboundEngine;

use crate::{EngineContext, LoopGuard};
use anyhow::{ensure, Context, Result};
use arc_swap::ArcSwap;
use protocol::{Command, Endpoint, Request};
use proxyfilter_core::EngineMode;
use proxyfilter_core::{
    AdvancedProtectionConfig, CompiledRuleSnapshot, DnsAndLeakConfig, PortAuth, PortProtocol,
    TelemetryStore,
};
use std::net::SocketAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::BufReader;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;
use tokio::task::JoinSet;
use tokio::time::timeout;

const CLIENT_HANDSHAKE: Duration = Duration::from_secs(10);
const UPSTREAM_HANDSHAKE: Duration = Duration::from_secs(15);
/// Wait before accepting again after the system refused, and how long it may
/// keep refusing before the listener counts as broken.
const ACCEPT_RETRY: Duration = Duration::from_millis(200);
const ACCEPT_GIVE_UP: Duration = Duration::from_secs(60);

pub(crate) fn next_connection_id() -> u64 {
    static NEXT_CONN_ID: AtomicU64 = AtomicU64::new(100);
    NEXT_CONN_ID.fetch_add(1, Ordering::Relaxed)
}

#[derive(Debug)]
struct Blocked(&'static str);

impl std::fmt::Display for Blocked {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0)
    }
}

impl std::error::Error for Blocked {}

impl Blocked {
    fn check(reason: Option<&'static str>) -> Result<()> {
        match reason {
            Some(reason) => Err(Self(reason).into()),
            None => Ok(()),
        }
    }
}

// Empty identity fields must stay empty during evaluation: display labels would
// otherwise match executable globs when the OS cannot identify a TCP client.
#[derive(Clone, Default)]
struct ClientProcess {
    pid: u32,
    name: String,
    path: String,
}

async fn client_process(peer: SocketAddr, listener: SocketAddr) -> ClientProcess {
    if !cfg!(any(windows, target_os = "linux", target_os = "macos")) {
        return ClientProcess::default();
    }
    match timeout(
        Duration::from_secs(2),
        crate::process::resolver::resolve_peer(peer, listener),
    )
    .await
    {
        Ok(Some(process)) => ClientProcess {
            pid: process.pid,
            name: process.name,
            path: process.path,
        },
        _ => ClientProcess::default(),
    }
}

// Read together at accept, and again when validating cached UDP destinations.
struct Published {
    mode: EngineMode,
    ctx: Arc<EngineContext>,
}

struct Session {
    mode: EngineMode,
    listener: SocketAddr,
    peer: SocketAddr,
    started: Instant,
    rules: Arc<CompiledRuleSnapshot>,
    protection: Arc<AdvancedProtectionConfig>,
    dns: Arc<DnsAndLeakConfig>,
    telemetry: Arc<TelemetryStore>,
    loop_guard: Arc<LoopGuard>,
    port: Option<Arc<PortBinding>>,
    auth: Option<Arc<PortAuth>>,
    accepts: PortProtocol,
}

impl Session {
    fn new(current: &Published, listener: SocketAddr, peer: SocketAddr) -> Self {
        let ctx = &current.ctx;
        Self {
            mode: current.mode,
            listener,
            peer,
            started: Instant::now(),
            rules: ctx.rules.snapshot(),
            protection: ctx.protection.load_full(),
            dns: ctx.dns_cfg.load_full(),
            telemetry: Arc::clone(&ctx.telemetry),
            loop_guard: Arc::clone(&ctx.loop_guard),
            port: ctx.port.clone(),
            auth: match &ctx.port {
                Some(port) => port.config.auth.clone().map(Arc::new),
                None => ctx.stack.mixed_auth.clone(),
            },
            accepts: match &ctx.port {
                Some(port) => port.config.protocol,
                None => ctx.stack.mixed_protocol,
            },
        }
    }

    async fn serve(self, stream: TcpStream, context: Arc<ArcSwap<Published>>) -> Result<()> {
        let deadline = tokio::time::Instant::now() + CLIENT_HANDSHAKE;
        let mut client = BufReader::new(stream);
        let request = tokio::time::timeout_at(
            deadline,
            protocol::negotiate(&mut client, self.auth.as_deref(), self.accepts),
        )
        .await
        .context("Mixed handshake timeout")??;
        let process = if self.peer.ip().to_canonical().is_loopback() {
            client_process(self.peer, self.listener).await
        } else {
            ClientProcess::default()
        };
        if request.command == Command::UdpAssociate {
            ensure!(client.buffer().is_empty(), "unexpected UDP control payload");
            let listener = self.listener;
            drop(self);
            return udp::associate(
                client.into_inner(),
                listener,
                request.target.host,
                request.target.port,
                context,
                process,
            )
            .await;
        }
        self.relay(client, process, request).await
    }
}

/// Serve a pre-bound loopback listener. Sending `true` or dropping all senders
/// releases the socket and cancels and joins all sessions before returning.
pub async fn serve_listener(
    listener: TcpListener,
    ctx: Arc<EngineContext>,
    rx: watch::Receiver<bool>,
) {
    let current = Published {
        mode: EngineMode::MixedInbound,
        ctx,
    };
    serve(listener, Arc::new(ArcSwap::from_pointee(current)), rx).await;
}

async fn serve(
    listener: TcpListener,
    context: Arc<ArcSwap<Published>>,
    mut rx: watch::Receiver<bool>,
) {
    let Ok(local) = listener.local_addr() else {
        return;
    };
    if !local.ip().to_canonical().is_loopback()
        && context
            .load()
            .ctx
            .port
            .as_ref()
            .is_none_or(|p| p.address != local)
    {
        return;
    }
    let guard = Arc::clone(&context.load().ctx.loop_guard);
    guard.register_listener(local);
    let _registration = port::Registration(guard, local);
    let initial = context.load_full();
    if let Some(port) = &initial.ctx.port {
        tokio::select! {
            _ = port.wait()=>{},
            _ = rx.changed()=>return,
        }
    }
    drop(initial);
    tracing::info!(%local, "Mixed listener active");
    let mut sessions = JoinSet::new();
    let mut refused_since = None;
    while !*rx.borrow_and_update() {
        tokio::select! {
            biased;
            changed = rx.changed() => if changed.is_err() { break; },
            Some(result) = sessions.join_next(), if !sessions.is_empty() => {
                if let Err(err) = result {
                    tracing::warn!(%err, "Mixed session task stopped");
                }
            }
            connection = listener.accept() => match connection {
                Ok((stream, peer)) => {
                    refused_since = None;
                    let _ = stream.set_nodelay(true);
                    // Do not queue tasks waiting on a permit: a burst of half-open
                    // HTTP/SOCKS handshakes must consume bounded memory and sockets.
                    let current=context.load_full();
                    if !port::permits(&current.ctx,local,peer.ip()) { continue; }
                    let limit = crate::limits::flow_limit(&current.ctx);
                    if sessions.len() >= limit {
                        crate::limits::note_limit_reached(&current.ctx, "Mixed", limit);
                        continue;
                    }
                    let context = Arc::clone(&context);
                    let session = Session::new(&current, local, peer);
                    sessions.spawn(async move {
                        if let Err(err) = session.serve(stream, context).await {
                            tracing::debug!(%err, "Mixed client closed");
                        }
                    });
                }
                Err(err) if matches!(err.kind(), std::io::ErrorKind::Interrupted
                    | std::io::ErrorKind::ConnectionAborted | std::io::ErrorKind::ConnectionReset) => continue,
                // Running out of file handles or buffers passes as connections
                // close. Stopping here would leave the proxy off until someone
                // restarts it by hand.
                Err(err) => {
                    let since = *refused_since.get_or_insert_with(|| {
                        tracing::warn!(%err, "Mixed listener cannot accept, retrying");
                        Instant::now()
                    });
                    if since.elapsed() >= ACCEPT_GIVE_UP {
                        tracing::warn!(%err, "Mixed listener failed");
                        break;
                    }
                    let _ = timeout(ACCEPT_RETRY, rx.changed()).await;
                }
            }
        }
    }
    drop(listener);
    sessions.shutdown().await;
}
