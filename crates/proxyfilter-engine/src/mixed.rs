//! Explicit local proxy only. No transparent interception or system settings.

mod dial;
mod http;
mod lifecycle;
mod pac;
mod protocol;
pub(crate) mod socks;
mod tcp;
pub(crate) mod udp;

pub(crate) use lifecycle::LoopbackRunner;
pub use lifecycle::{MixedInboundEngine, SystemProxyPacEngine};

use crate::{EngineContext, LoopGuard};
use anyhow::{ensure, Context, Result};
use arc_swap::ArcSwap;
use protocol::{Command, Endpoint, Request};
use proxyfilter_core::EngineMode;
use proxyfilter_core::{
    AdvancedProtectionConfig, CompiledRuleSnapshot, DnsAndLeakConfig, TelemetryStore,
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

const MAX_SESSIONS: usize = 256;
const CLIENT_HANDSHAKE: Duration = Duration::from_secs(10);
const UPSTREAM_HANDSHAKE: Duration = Duration::from_secs(15);

fn next_connection_id() -> u64 {
    static NEXT_CONN_ID: AtomicU64 = AtomicU64::new(100);
    NEXT_CONN_ID.fetch_add(1, Ordering::Relaxed)
}

#[derive(Debug, thiserror::Error)]
#[error("{0}")]
struct Blocked(&'static str);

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
    let lookup =
        tokio::task::spawn_blocking(move || crate::process::lookup_tcp_peer(peer, listener));
    match timeout(Duration::from_secs(2), lookup).await {
        Ok(Ok(Some(process))) => ClientProcess {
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
        }
    }

    async fn serve(
        self,
        stream: TcpStream,
        context: Arc<ArcSwap<Published>>,
        mut signal: watch::Receiver<bool>,
    ) -> Result<()> {
        let deadline = tokio::time::Instant::now() + CLIENT_HANDSHAKE;
        if self.mode == EngineMode::SystemProxyPac {
            let mut prefix = [0u8; 6];
            let peeked = tokio::time::timeout_at(deadline, stream.peek(&mut prefix)).await??;
            let looks_like_absolute_get = peeked >= 5
                && prefix[..4].eq_ignore_ascii_case(b"GET ")
                && prefix[4].eq_ignore_ascii_case(&b'h');
            if peeked >= 1 && prefix[0] == b'G' && !looks_like_absolute_get {
                // A pending connection must not open a new PAC request after opt-out.
                ensure!(context.load().mode == self.mode, "PAC 已关闭");
                return tokio::select! {
                    biased;
                    // Cancel even a partially received GET when the user disables PAC.
                    _ = signal.changed() => Ok(()),
                    result = pac::serve(stream) => result,
                };
            }
        }
        let mut client = BufReader::new(stream);
        let request = tokio::time::timeout_at(deadline, protocol::negotiate(&mut client))
            .await
            .context("Mixed handshake timeout")??;
        let process = client_process(self.peer, self.listener).await;
        if request.command == Command::UdpAssociate {
            ensure!(client.buffer().is_empty(), "unexpected UDP control payload");
            drop(self);
            return udp::associate(
                client.into_inner(),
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
    if !local.ip().is_loopback() {
        tracing::warn!(%local, "refusing non-loopback Mixed listener");
        return;
    }
    tracing::info!(%local, "Mixed listener active");
    let mut sessions = JoinSet::new();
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
                    // Do not queue tasks waiting on a permit: a burst of half-open
                    // HTTP/SOCKS handshakes must consume bounded memory and sockets.
                    if sessions.len() >= MAX_SESSIONS || !peer.ip().is_loopback() { continue; }
                    let context = Arc::clone(&context);
                    let signal = rx.clone();
                    let session = Session::new(&context.load(), local, peer);
                    sessions.spawn(async move {
                        if let Err(err) = session.serve(stream, context, signal).await {
                            tracing::debug!(%err, "Mixed client closed");
                        }
                    });
                }
                Err(err) if matches!(err.kind(), std::io::ErrorKind::Interrupted
                    | std::io::ErrorKind::ConnectionAborted | std::io::ErrorKind::ConnectionReset) => continue,
                Err(err) => {
                    tracing::warn!(%err, "Mixed listener failed");
                    break;
                }
            }
        }
    }
    drop(listener);
    sessions.shutdown().await;
}
