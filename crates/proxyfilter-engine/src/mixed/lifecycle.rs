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
    worker: Option<Worker>,
}

fn listen_address(configured: &str) -> Result<SocketAddr> {
    let address = match configured.split_once(':') {
        Some((host, port)) if host.eq_ignore_ascii_case("localhost") => {
            SocketAddr::from((Ipv4Addr::LOCALHOST, port.parse().context("本机端口不正确")?))
        }
        _ => configured.parse().context("请使用本机回环地址和端口")?,
    };
    ensure!(address.ip().is_loopback(), "本机代理只允许监听回环地址");
    Ok(address)
}

fn bind(addr: SocketAddr) -> Result<TcpListener> {
    let listener = TcpListener::bind(addr).with_context(|| format!("本机代理无法绑定 {addr}"))?;
    listener.set_nonblocking(true)?;
    Ok(listener)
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

/// Reusable loopback TCP/UDP listener runner shared by LocalEngine and DirectNicEngine.
pub(crate) struct LoopbackRunner {
    state: Mutex<State>,
}

impl LoopbackRunner {
    pub(crate) fn new(mode: EngineMode) -> Self {
        Self {
            state: Mutex::new(State {
                mode,
                reservation: None,
                worker: None,
            }),
        }
    }

    pub(crate) fn mode(&self) -> EngineMode {
        self.state.lock().mode
    }

    pub(crate) fn status(&self) -> EngineStatus {
        match self.state.lock().worker.as_ref() {
            Some(worker) if worker.thread.is_finished() => EngineStatus::Degraded,
            Some(_) => EngineStatus::Running,
            None => EngineStatus::Stopped,
        }
    }

    pub(crate) fn prepare(&self, ctx: Arc<EngineContext>) -> Result<()> {
        let address = listen_address(&ctx.mixed_listen_addr)?;
        let mut state = self.state.lock();
        ensure!(
            state.worker.is_none() && state.reservation.is_none(),
            "本机代理正在运行或端口已预留"
        );
        state.reservation = Some((address, bind(address)?));
        Ok(())
    }

    pub(crate) fn start(&self, ctx: Arc<EngineContext>) -> Result<()> {
        let address = listen_address(&ctx.mixed_listen_addr)?;
        let mut state = self.state.lock();
        ensure!(state.worker.is_none(), "本机代理正在运行");
        if let Some((requested, _)) = &state.reservation {
            ensure!(*requested == address, "请求的地址与预留的监听地址不一致");
        }
        let listener = match state.reservation.take() {
            Some((_, listener)) => listener,
            None => bind(address)?,
        };
        let listen_addr = ctx.mixed_listen_addr.clone();
        let mode = state.mode;
        let telemetry = ctx.telemetry.clone();
        state.worker = Some(start_worker(listener, Published { mode, ctx })?);
        telemetry.mem_logs().push(
            MemLogLevel::Info,
            MemLogCategory::Engine,
            "listener",
            format!("Started {mode:?} on {listen_addr}"),
        );
        Ok(())
    }

    pub(crate) fn replace_context(&self, ctx: Arc<EngineContext>) -> Result<()> {
        let state = self.state.lock();
        let mode = state.mode;
        let worker = state.worker.as_ref().context("本机代理尚未启动")?;
        ensure!(!worker.thread.is_finished(), "本机代理监听已退出");
        ensure!(
            listen_address(&worker.context.load().ctx.mixed_listen_addr)?
                == listen_address(&ctx.mixed_listen_addr)?,
            "新监听地址须先独立绑定"
        );
        worker.context.store(Arc::new(Published { mode, ctx }));
        Ok(())
    }

    pub(crate) fn stop(&self) -> Result<()> {
        let mut state = self.state.lock();
        state.reservation = None;
        if let Some(worker) = state.worker.take() {
            let published = worker.context.load_full();
            let mode = published.mode;
            let listen_addr = published.ctx.mixed_listen_addr.clone();
            let telemetry = published.ctx.telemetry.clone();
            drop(published);
            let _ = worker.shutdown.send(true);
            if worker.thread.join().is_err() {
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
        }
        Ok(())
    }
}

impl Drop for LoopbackRunner {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

/// Local listener shared by two registration modes. The const parameter sets
/// the initial mode only, while live changes atomically replace the full policy.
pub struct LocalEngine<const PAC: bool> {
    state: Mutex<State>,
}

/// Explicit HTTP CONNECT and SOCKS5, with no PAC endpoint by default.
pub type MixedInboundEngine = LocalEngine<false>;
/// The same proxy with a manual loopback PAC URL. Never writes system settings.
pub type SystemProxyPacEngine = LocalEngine<true>;

impl<const PAC: bool> Default for LocalEngine<PAC> {
    fn default() -> Self {
        let mode = if PAC {
            EngineMode::SystemProxyPac
        } else {
            EngineMode::MixedInbound
        };
        Self {
            state: Mutex::new(State {
                mode,
                reservation: None,
                worker: None,
            }),
        }
    }
}

impl<const PAC: bool> LocalEngine<PAC> {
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
        ensure!(
            listen_address(&worker.context.load().ctx.mixed_listen_addr)?
                == listen_address(&ctx.mixed_listen_addr)?,
            "新监听地址须先独立绑定"
        );
        worker.context.store(Arc::new(Published { mode, ctx }));
        if state.mode == EngineMode::SystemProxyPac && mode != state.mode {
            // A false update cancels any outstanding PAC exchanges, not the
            // listener or accepted TCP tunnels. True is reserved for stop().
            worker.shutdown.send_replace(false);
        }
        state.mode = mode;
        Ok(())
    }
}

impl<const PAC: bool> Drop for LocalEngine<PAC> {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

impl<const PAC: bool> TrafficEngine for LocalEngine<PAC> {
    fn mode(&self) -> EngineMode {
        self.state.lock().mode
    }
    fn name(&self) -> &'static str {
        if self.mode() == EngineMode::SystemProxyPac {
            "本机代理 + 手动 PAC 地址"
        } else {
            "本地 Mixed 入站代理 (HTTP CONNECT / SOCKS5)"
        }
    }
    fn stage(&self) -> ImplementationStage {
        ImplementationStage::Real
    }
    fn capabilities(&self) -> EngineCapabilities {
        let mut notes = String::from("仅限回环地址、客户端显式配置；支持明文 HTTP、HTTP CONNECT / SOCKS5 TCP、SOCKS5 UDP ASSOCIATE。上游仅支持无认证 HTTP CONNECT（TCP）和 SOCKS5。Windows 与 Linux 按 TCP 对端尽力识别应用。");
        if self.mode() == EngineMode::SystemProxyPac {
            notes.push_str(
                "请在支持 SOCKS5 PAC 的客户端手动填写本机 /proxy.pac 地址，不会修改系统代理。",
            );
        }
        EngineCapabilities {
            tcp: true,
            udp: true,
            process_attribution: cfg!(any(windows, target_os = "linux", target_os = "macos")),
            anti_cheat_safe: false,
            zero_drop_on_exit: false,
            requires_admin: false,
            requires_driver: false,
            notes,
        }
    }
    fn status(&self) -> EngineStatus {
        match self.state.lock().worker.as_ref() {
            Some(worker) if worker.thread.is_finished() => EngineStatus::Degraded,
            Some(_) => EngineStatus::Running,
            None => EngineStatus::Stopped,
        }
    }
    fn prepare(&self, ctx: Arc<EngineContext>) -> Result<()> {
        let address = listen_address(&ctx.mixed_listen_addr)?;
        let mut state = self.state.lock();
        ensure!(
            state.worker.is_none() && state.reservation.is_none(),
            "本机代理正在运行或端口已预留"
        );
        state.reservation = Some((address, bind(address)?));
        Ok(())
    }
    fn start(&self, ctx: Arc<EngineContext>) -> Result<()> {
        let address = listen_address(&ctx.mixed_listen_addr)?;
        let mut state = self.state.lock();
        ensure!(state.worker.is_none(), "本机代理正在运行");
        if let Some((requested, _)) = &state.reservation {
            ensure!(*requested == address, "请求的地址与预留的监听地址不一致");
        }
        // Transfer ownership. Duplicating and closing the original listener on
        // Windows can strand a pending accept after registration with Tokio.
        let listener = match state.reservation.take() {
            Some((_, listener)) => listener,
            None => bind(address)?,
        };
        let listen_addr = ctx.mixed_listen_addr.clone();
        let mode = state.mode;
        let telemetry = ctx.telemetry.clone();
        state.worker = Some(start_worker(listener, Published { mode, ctx })?);
        telemetry.mem_logs().push(
            MemLogLevel::Info,
            MemLogCategory::Engine,
            "listener",
            format!("Started {mode:?} on {listen_addr}"),
        );
        Ok(())
    }
    fn replace_context(&self, ctx: Arc<EngineContext>) -> Result<()> {
        self.publish(None, ctx)
    }
    fn can_switch_in_place(&self, mode: EngineMode) -> bool {
        matches!(mode, EngineMode::MixedInbound | EngineMode::SystemProxyPac)
    }
    fn replace_mode_context(&self, mode: EngineMode, ctx: Arc<EngineContext>) -> Result<()> {
        self.publish(Some(mode), ctx)
    }
    fn stop(&self) -> Result<()> {
        let mut state = self.state.lock();
        state.reservation = None;
        if let Some(worker) = state.worker.take() {
            let published = worker.context.load_full();
            let mode = published.mode;
            let listen_addr = published.ctx.mixed_listen_addr.clone();
            let telemetry = published.ctx.telemetry.clone();
            drop(published);
            let _ = worker.shutdown.send(true);
            if worker.thread.join().is_err() {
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
        }
        Ok(())
    }
}
