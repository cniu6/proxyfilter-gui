//! Reserve a real socket before activation; the owned executor permits synchronous
//! stop/rebind even when the caller is itself a single-threaded Tokio runtime.

use super::serve;
use crate::{EngineCapabilities, EngineContext, EngineStatus, TrafficEngine};
use anyhow::{bail, ensure, Context, Result};
use arc_swap::ArcSwap;
use parking_lot::Mutex;
use proxyfiter_core::{EngineMode, ImplementationStage};
use std::net::{Ipv4Addr, SocketAddr, TcpListener};
use std::sync::{mpsc, Arc};
use std::thread::{self, JoinHandle};
use std::time::Duration;
use tokio::sync::watch;

#[derive(Default)]
enum Lifecycle {
    #[default]
    Stopped,
    Reserved {
        requested: SocketAddr,
        listener: TcpListener,
    },
    Running {
        context: Arc<ArcSwap<EngineContext>>,
        shutdown: watch::Sender<bool>,
        worker: JoinHandle<()>,
    },
}

fn listen_address(configured: &str) -> Result<SocketAddr> {
    let address = match configured.split_once(':') {
        Some((host, port)) if host.eq_ignore_ascii_case("localhost") => {
            SocketAddr::from((Ipv4Addr::LOCALHOST, port.parse()?))
        }
        _ => configured
            .parse()
            .context("Mixed requires a loopback IP:port")?,
    };
    ensure!(
        address.ip().is_loopback(),
        "Mixed may only listen on loopback"
    );
    Ok(address)
}

fn bind(addr: SocketAddr) -> Result<TcpListener> {
    let listener = TcpListener::bind(addr).with_context(|| format!("Mixed bind {addr} failed"))?;
    listener.set_nonblocking(true)?;
    Ok(listener)
}

fn start_worker(listener: TcpListener, ctx: Arc<EngineContext>) -> Result<Lifecycle> {
    let context = Arc::new(ArcSwap::from(ctx));
    let worker_context = Arc::clone(&context);
    let (shutdown, rx) = watch::channel(false);
    let (tx, ready) = mpsc::sync_channel(1);
    let worker = thread::Builder::new()
        .name("mixed-listener".into())
        .spawn(move || {
            let initialize = || -> Result<_> {
                let runtime = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .max_blocking_threads(16)
                    .build()?;
                let listener = {
                    let _entered = runtime.enter();
                    tokio::net::TcpListener::from_std(listener)?
                };
                Ok((runtime, listener))
            };
            match initialize() {
                Ok((runtime, listener)) => {
                    if tx.send(Ok(())).is_ok() {
                        runtime.block_on(serve(listener, worker_context, rx));
                    }
                    // Native lookups cannot be aborted. Never wait indefinitely on a resolver.
                    runtime.shutdown_timeout(Duration::from_secs(1));
                }
                Err(error) => {
                    let _ = tx.send(Err(error));
                }
            }
        })?;
    ready
        .recv()
        .context("Mixed initialization thread exited")??;
    Ok(Lifecycle::Running {
        context,
        shutdown,
        worker,
    })
}

/// Loopback-only Mixed server; owns its listener and all TCP/UDP sessions.
#[derive(Default)]
pub struct MixedInboundEngine {
    lifecycle: Mutex<Lifecycle>,
}

impl MixedInboundEngine {
    /// Create a stopped engine without opening sockets.
    pub fn new() -> Self {
        Self::default()
    }
}

impl Drop for MixedInboundEngine {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

impl TrafficEngine for MixedInboundEngine {
    fn mode(&self) -> EngineMode {
        EngineMode::MixedInbound
    }
    fn name(&self) -> &'static str {
        "本地 Mixed 入站代理 (HTTP CONNECT / SOCKS5)"
    }
    fn stage(&self) -> ImplementationStage {
        ImplementationStage::Real
    }
    fn capabilities(&self) -> EngineCapabilities {
        EngineCapabilities {
            tcp: true,
            udp: true,
            process_attribution: cfg!(windows),
            anti_cheat_safe: false,
            zero_drop_on_exit: false,
            requires_admin: false,
            requires_driver: false,
            notes: "仅限回环地址、客户端显式配置；HTTP CONNECT / SOCKS5 TCP、SOCKS5 UDP ASSOCIATE。上游仅支持无认证 HTTP CONNECT（TCP）和 SOCKS5。Windows 按 TCP 对端尽力识别应用；不会接管系统流量。".to_string(),
        }
    }
    fn status(&self) -> EngineStatus {
        match &*self.lifecycle.lock() {
            Lifecycle::Running { worker, .. } if worker.is_finished() => EngineStatus::Degraded,
            Lifecycle::Running { .. } => EngineStatus::Running,
            _ => EngineStatus::Stopped,
        }
    }
    fn prepare(&self, ctx: Arc<EngineContext>) -> Result<()> {
        let requested = listen_address(&ctx.mixed_listen_addr)?;
        let mut state = self.lifecycle.lock();
        ensure!(
            matches!(*state, Lifecycle::Stopped),
            "Mixed engine is already reserved or running"
        );
        *state = Lifecycle::Reserved {
            requested,
            listener: bind(requested)?,
        };
        Ok(())
    }
    fn start(&self, ctx: Arc<EngineContext>) -> Result<()> {
        let address = listen_address(&ctx.mixed_listen_addr)?;
        let mut state = self.lifecycle.lock();
        if let Lifecycle::Reserved { requested, .. } = &*state {
            ensure!(
                *requested == address,
                "Mixed reserved address differs from requested address"
            );
        }
        ensure!(
            !matches!(*state, Lifecycle::Running { .. }),
            "Mixed engine is already running"
        );
        let listener = match std::mem::take(&mut *state) {
            Lifecycle::Stopped => bind(address)?,
            Lifecycle::Reserved { listener, .. } => listener,
            Lifecycle::Running { .. } => unreachable!(),
        };
        *state = start_worker(listener, ctx)?;
        Ok(())
    }
    fn replace_context(&self, ctx: Arc<EngineContext>) -> Result<()> {
        let state = self.lifecycle.lock();
        let Lifecycle::Running {
            context, worker, ..
        } = &*state
        else {
            bail!("Mixed listener is not running");
        };
        ensure!(!worker.is_finished(), "Mixed listener has failed");
        ensure!(
            listen_address(&context.load().mixed_listen_addr)?
                == listen_address(&ctx.mixed_listen_addr)?,
            "listener address change requires a new engine"
        );
        context.store(ctx);
        Ok(())
    }
    fn stop(&self) -> Result<()> {
        let mut state = self.lifecycle.lock();
        if let Lifecycle::Running {
            shutdown, worker, ..
        } = std::mem::take(&mut *state)
        {
            let _ = shutdown.send(true);
            ensure!(worker.join().is_ok(), "Mixed listener thread failed");
        }
        Ok(())
    }
}

/// Placeholder only. Enabling system-wide proxy settings requires a separate, reversible implementation.
pub struct SystemProxyPacEngine {
    status: Mutex<EngineStatus>,
}

impl Default for SystemProxyPacEngine {
    fn default() -> Self {
        Self {
            status: Mutex::new(EngineStatus::Stopped),
        }
    }
}

impl SystemProxyPacEngine {
    /// Construct the descriptor without modifying any OS preferences.
    pub fn new() -> Self {
        Self::default()
    }
}

impl TrafficEngine for SystemProxyPacEngine {
    fn mode(&self) -> EngineMode {
        EngineMode::SystemProxyPac
    }
    fn name(&self) -> &'static str {
        "系统代理 / PAC（预留）"
    }
    fn stage(&self) -> ImplementationStage {
        ImplementationStage::PreRegisteredStub
    }
    fn capabilities(&self) -> EngineCapabilities {
        EngineCapabilities {
            tcp: false,
            udp: false,
            process_attribution: false,
            anti_cheat_safe: false,
            zero_drop_on_exit: false,
            requires_admin: false,
            requires_driver: false,
            notes: "尚未实现系统设置写入或 PAC 服务，不会自动启动 Mixed；请手动配置应用。"
                .to_string(),
        }
    }
    fn status(&self) -> EngineStatus {
        *self.status.lock()
    }
    fn prepare(&self, _ctx: Arc<EngineContext>) -> Result<()> {
        bail!("系统代理 / PAC 尚未实现")
    }
    fn start(&self, ctx: Arc<EngineContext>) -> Result<()> {
        *self.status.lock() = EngineStatus::StubReady;
        self.prepare(ctx)
    }
    fn stop(&self) -> Result<()> {
        *self.status.lock() = EngineStatus::Stopped;
        Ok(())
    }
}
