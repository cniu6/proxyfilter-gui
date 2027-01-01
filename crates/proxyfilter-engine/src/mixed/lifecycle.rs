//! Reserve the socket before publishing settings. A dedicated Tokio worker
//! allows synchronous stop/rebind even on a single-threaded caller runtime.

use super::{serve, Published};
use crate::{EngineCapabilities, EngineContext, EngineStatus, TrafficEngine};
use anyhow::{bail, ensure, Context, Result};
use arc_swap::ArcSwap;
use parking_lot::Mutex;
use proxyfilter_core::{EngineMode, ImplementationStage, MemLogCategory, MemLogLevel};
use std::net::{Ipv4Addr, SocketAddr, TcpListener};
use std::sync::{mpsc, Arc};
use std::thread::{self, JoinHandle};
use std::time::Duration;
use tokio::sync::watch;

struct Worker {
    context: Arc<ArcSwap<Published>>,
    shutdown: watch::Sender<bool>,
    thread: JoinHandle<()>,
}

struct State {
    mode: EngineMode,
    reservation: Option<(SocketAddr, TcpListener)>,
    /// What the running listener bound; differs from the configured address
    /// when that one was busy.
    bound: Option<SocketAddr>,
    worker: Option<Worker>,
    /// Built-in resolver (and optional loopback listener) while Mixed runs.
    dns: Option<crate::dns::DnsRuntime>,
}

pub(super) fn listen_address(configured: &str) -> Result<SocketAddr> {
    let address = match configured.split_once(':') {
        Some((host, port)) if host.eq_ignore_ascii_case("localhost") => {
            SocketAddr::from((Ipv4Addr::LOCALHOST, port.parse().context("本机端口不正确")?))
        }
        _ => configured.parse().context("请使用本机回环地址和端口")?,
    };
    ensure!(
        address.ip().to_canonical().is_loopback(),
        "本机代理只允许监听回环地址"
    );
    Ok(address)
}

fn bind(addr: SocketAddr) -> Result<TcpListener> {
    let listener = TcpListener::bind(addr).with_context(|| format!("本机代理无法绑定 {addr}"))?;
    crate::widen_relay_window(&listener);
    listener.set_nonblocking(true)?;
    Ok(listener)
}

/// Bind `configured`, or while another program holds it the first free
/// fallback. Independent ports and ports the user chose have none.
fn bind_listener(configured: SocketAddr, ctx: &EngineContext) -> Result<TcpListener> {
    let first = bind(configured);
    if first.is_ok() || ctx.port.is_some() {
        return first;
    }
    let other = ctx
        .stack
        .fallback_ports
        .iter()
        .find_map(|&port| bind(SocketAddr::new(configured.ip(), port)).ok());
    other.map_or(first, Ok)
}

fn start_worker(listener: TcpListener, settings: Published) -> Result<Worker> {
    let context = Arc::new(ArcSwap::from_pointee(settings));
    let worker_context = Arc::clone(&context);
    let (shutdown, rx) = watch::channel(false);
    let (tx, ready) = mpsc::sync_channel(1);
    let thread = thread::Builder::new()
        .name("mixed-listener".into())
        .spawn(move || {
            let initialize = || -> Result<_> {
                let runtime = tokio::runtime::Builder::new_multi_thread()
                    .worker_threads(
                        std::env::var("PF_MIXED_WORKERS")
                            .ok()
                            .and_then(|v| v.parse().ok())
                            .unwrap_or_else(crate::limits::relay_workers),
                    )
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
                    // Publish loop protection before the caller sees a successful start.
                    let guard = Arc::clone(&worker_context.load().ctx.loop_guard);
                    let Ok(local) = listener.local_addr() else {
                        return;
                    };
                    guard.register_listener(local);
                    if tx.send(Ok(())).is_ok() {
                        runtime.block_on(serve(listener, worker_context, rx));
                    } else {
                        guard.unregister_listener(local);
                    }
                    // Native lookups cannot be aborted. Do not wait indefinitely on a resolver.
                    runtime.shutdown_timeout(Duration::from_secs(1));
                }
                Err(error) => {
                    let _ = tx.send(Err(error));
                }
            }
        })?;
    ready.recv().context("本机代理监听线程初始化失败")??;
    Ok(Worker {
        context,
        shutdown,
        thread,
    })
}

/// Start the built-in resolver when enabled. Mixed never takes over DNS: clients
/// opt in by pointing at the optional loopback listener.
fn start_dns(ctx: &EngineContext) -> Result<Option<crate::dns::DnsRuntime>> {
    let cfg = ctx.dns_cfg.load_full();
    // Beside a capture engine its resolver is already running.
    if !cfg.server.enabled || ctx.stack.companion {
        return Ok(None);
    }
    let listen = (cfg.server.listen_port != 0)
        .then(|| SocketAddr::from((Ipv4Addr::LOCALHOST, cfg.server.listen_port)));
    let runtime = crate::dns::DnsRuntime::start(
        &cfg.server,
        false,
        crate::tun::device::OutboundGuard::None,
        listen,
    )?;
    ctx.telemetry.mem_logs().push(
        MemLogLevel::Info,
        MemLogCategory::Engine,
        "dns",
        format!(
            "Built-in DNS started ({:?}, listener {:?})",
            cfg.server.mode,
            runtime.listen_addr()
        ),
    );
    Ok(Some(runtime))
}

/// Explicit loopback HTTP CONNECT and SOCKS5 proxy listener.
pub struct MixedInboundEngine {
    state: Mutex<State>,
}

impl Default for MixedInboundEngine {
    fn default() -> Self {
        Self {
            state: Mutex::new(State {
                mode: EngineMode::MixedInbound,
                reservation: None,
                bound: None,
                worker: None,
                dns: None,
            }),
        }
    }
}

impl MixedInboundEngine {
    /// Construct a stopped local engine without acquiring any sockets.
    pub fn new() -> Self {
        Self::default()
    }

    fn publish(&self, mode: Option<EngineMode>, ctx: Arc<EngineContext>) -> Result<()> {
        let mut state = self.state.lock();
        let mode = mode.unwrap_or(state.mode);
        ensure!(self.can_switch_in_place(mode), "不支持切换到此运行模式");
        let worker = state.worker.as_ref().context("本机代理尚未启动")?;
        ensure!(!worker.thread.is_finished(), "本机代理监听已退出");
        // The address may also be spelled out as the one a fallback landed on.
        let next = super::port::address(&ctx)?;
        ensure!(
            super::port::address(&worker.context.load().ctx)? == next || state.bound == Some(next),
            "新监听地址须先独立绑定"
        );
        worker.context.store(Arc::new(Published { mode, ctx }));
        state.mode = mode;
        Ok(())
    }
}

impl Drop for MixedInboundEngine {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

impl TrafficEngine for MixedInboundEngine {
    fn mode(&self) -> EngineMode {
        self.state.lock().mode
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
            process_attribution: cfg!(any(windows, target_os = "linux", target_os = "macos")),
            requires_admin: false,
            requires_driver: false,
        }
    }
    fn status(&self) -> EngineStatus {
        match self.state.lock().worker.as_ref() {
            Some(worker) if worker.thread.is_finished() => EngineStatus::Degraded,
            Some(_) => EngineStatus::Running,
            None => EngineStatus::Stopped,
        }
    }
    fn listen_address(&self) -> Option<SocketAddr> {
        let state = self.state.lock();
        let worker = state.worker.as_ref()?;
        state.bound.filter(|_| !worker.thread.is_finished())
    }
    fn prepare(&self, ctx: Arc<EngineContext>) -> Result<()> {
        let address = super::port::address(&ctx)?;
        let mut state = self.state.lock();
        ensure!(
            state.worker.is_none() && state.reservation.is_none(),
            "本机代理正在运行或端口已预留"
        );
        if let Some(port) = &ctx.port {
            port.validate_interface()?;
        }
        state.reservation = Some((address, bind_listener(address, &ctx)?));
        Ok(())
    }
    fn start(&self, ctx: Arc<EngineContext>) -> Result<()> {
        let address = super::port::address(&ctx)?;
        let mut state = self.state.lock();
        ensure!(state.worker.is_none(), "本机代理正在运行");
        if let Some((requested, _)) = &state.reservation {
            ensure!(*requested == address, "请求的地址与预留的监听地址不一致");
        }
        // Transfer ownership. Duplicating and closing the original listener on
        // Windows can strand a pending accept after registration with Tokio.
        let listener = match state.reservation.take() {
            Some((_, listener)) => listener,
            None => {
                if let Some(port) = &ctx.port {
                    port.validate_interface()?;
                }
                bind_listener(address, &ctx)?
            }
        };
        let bound = listener.local_addr()?;
        let dns = start_dns(&ctx)?;
        let mode = state.mode;
        let telemetry = ctx.telemetry.clone();
        state.worker = Some(start_worker(listener, Published { mode, ctx })?);
        state.dns = dns;
        state.bound = Some(bound);
        if address.port() != 0 && bound != address {
            telemetry.mem_logs().push(
                MemLogLevel::Warn,
                MemLogCategory::Engine,
                "listener",
                format!("{address} is in use; listening on {bound} instead"),
            );
        }
        telemetry.mem_logs().push(
            MemLogLevel::Info,
            MemLogCategory::Engine,
            "listener",
            format!("Started {mode:?} on {bound}"),
        );
        Ok(())
    }
    fn replace_context(&self, ctx: Arc<EngineContext>) -> Result<()> {
        self.publish(None, ctx)
    }
    fn can_switch_in_place(&self, mode: EngineMode) -> bool {
        mode == EngineMode::MixedInbound
    }
    fn replace_mode_context(&self, mode: EngineMode, ctx: Arc<EngineContext>) -> Result<()> {
        self.publish(Some(mode), ctx)
    }
    fn stop(&self) -> Result<()> {
        let mut state = self.state.lock();
        state.reservation = None;
        let bound = state.bound.take();
        let worker = state.worker.take();
        // Keep `state.dns` alive while stopping the worker so in-flight sessions
        // continue seeing FakeIP mappings until the listener thread exits.
        drop(state);
        if let Some(worker) = worker {
            let published = worker.context.load_full();
            let mode = published.mode;
            let listen_addr = bound.map_or_else(
                || published.ctx.mixed_listen_addr.clone(),
                |a| a.to_string(),
            );
            let telemetry = published.ctx.telemetry.clone();
            drop(published);
            let _ = worker.shutdown.send(true);
            let joined = worker.thread.join();
            self.state.lock().dns = None;
            if joined.is_err() {
                telemetry.mem_logs().push(
                    MemLogLevel::Error,
                    MemLogCategory::Error,
                    "listener",
                    format!("Listener thread exited abnormally ({mode:?} on {listen_addr})"),
                );
                bail!("本机代理监听线程异常退出");
            }
            telemetry.mem_logs().push(
                MemLogLevel::Info,
                MemLogCategory::Engine,
                "listener",
                format!("Stopped {mode:?} on {listen_addr}"),
            );
        } else {
            self.state.lock().dns = None;
        }
        Ok(())
    }
}
