//! L5: Cross-platform Layer-3 Virtual TUN Engine (`wintun.dll` on Windows 7–11
//! x64/ARM64/x86, `/dev/net/tun` on Linux, `utun` on macOS) + `smoltcp 0.14`
//! user-space IPv4/IPv6 TCP+UDP stack.

pub mod device;
pub mod stack;
#[cfg(unix)]
mod unix_tun;
pub(crate) mod upstream;
#[cfg(windows)]
mod windows_wintun;

use crate::os_compat::{assess_engine, probe_host, ReadinessLevel};
use crate::{EngineCapabilities, EngineContext, EngineStatus, TrafficEngine};
use anyhow::{bail, ensure, Context, Result};
use arc_swap::ArcSwap;
use device::{TunConfig, TunDevice};
use parking_lot::Mutex;
use proxyfilter_core::{EngineMode, ImplementationStage, MemLogCategory, MemLogLevel};
use std::net::{IpAddr, ToSocketAddrs};
use std::sync::{mpsc, Arc};
use std::thread::{self, JoinHandle};
use std::time::Duration;
use tokio::sync::watch;

struct RunningTun {
    ctx_swap: Arc<ArcSwap<EngineContext>>,
    shutdown: watch::Sender<bool>,
    thread: JoinHandle<()>,
    adapter_name: String,
}

/// Real Layer-3 virtual TUN engine with dynamic signed driver loading and `smoltcp 0.14`.
pub struct TunEngine {
    state: Mutex<Option<RunningTun>>,
}

impl Default for TunEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl TunEngine {
    pub fn new() -> Self {
        Self {
            state: Mutex::new(None),
        }
    }

    fn verify_prerequisites() -> Result<()> {
        let env = probe_host(None);
        let readiness = assess_engine(EngineMode::Tun, &env);
        match readiness.level {
            ReadinessLevel::Ready => Ok(()),
            _ => {
                if let Some(hint) = readiness.search_hint {
                    bail!("TUN 虚拟网卡未就绪：{}（{}）", readiness.reason, hint);
                }
                bail!("TUN 虚拟网卡未就绪：{}", readiness.reason);
            }
        }
    }

    fn collect_bypass_ips(ctx: &EngineContext) -> Vec<IpAddr> {
        let mut ips = Vec::new();
        for node in ctx.rules.snapshot().proxies() {
            let host = node
                .host
                .strip_prefix('[')
                .and_then(|h| h.strip_suffix(']'))
                .unwrap_or(&node.host);
            if let Ok(ip) = host.parse::<IpAddr>() {
                if !ips.contains(&ip) {
                    ips.push(ip);
                }
            } else if let Ok(addrs) = (host, node.port).to_socket_addrs() {
                for addr in addrs.take(4) {
                    let ip = addr.ip();
                    if !ips.contains(&ip) {
                        ips.push(ip);
                    }
                }
            }
        }
        ips
    }

    fn open_platform_device(cfg: &TunConfig) -> Result<Arc<dyn TunDevice>> {
        #[cfg(windows)]
        {
            Ok(Arc::new(windows_wintun::WintunDevice::open(cfg)?))
        }
        #[cfg(unix)]
        {
            Ok(Arc::new(unix_tun::UnixTunDevice::open(cfg)?))
        }
        #[cfg(not(any(windows, unix)))]
        {
            let _ = cfg;
            bail!("当前操作系统不支持 TUN 虚拟网卡")
        }
    }
}

impl Drop for TunEngine {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

impl TrafficEngine for TunEngine {
    fn mode(&self) -> EngineMode {
        EngineMode::Tun
    }

    fn name(&self) -> &'static str {
        "TUN 虚拟网卡 + smoltcp 用户态协议栈"
    }

    fn stage(&self) -> ImplementationStage {
        if cfg!(any(windows, target_os = "linux", target_os = "macos")) {
            ImplementationStage::Real
        } else {
            ImplementationStage::PreRegisteredStub
        }
    }

    fn capabilities(&self) -> EngineCapabilities {
        EngineCapabilities {
            tcp: cfg!(any(windows, target_os = "linux", target_os = "macos")),
            udp: cfg!(any(windows, target_os = "linux", target_os = "macos")),
            process_attribution: cfg!(any(windows, target_os = "linux", target_os = "macos")),
            anti_cheat_safe: true,
            zero_drop_on_exit: false,
            requires_admin: true,
            requires_driver: cfg!(windows),
            notes: "Layer-3 透明分流引擎：Windows 动态加载微软 WHQL 签名 wintun.dll（兼容 Win7–11 x64/ARM64/x86、Secure Boot 与 HVCI）并配置分裂默认路由与代理上游 /32 绕过路由；Linux 使用 /dev/net/tun，macOS 使用原生 utun；内置 smoltcp 0.14 双栈 TCP/UDP 协议栈。".to_owned(),
        }
    }

    fn status(&self) -> EngineStatus {
        match self.state.lock().as_ref() {
            Some(run) if run.thread.is_finished() => EngineStatus::Degraded,
            Some(_) => EngineStatus::Running,
            None => EngineStatus::Stopped,
        }
    }

    fn prepare(&self, _ctx: Arc<EngineContext>) -> Result<()> {
        ensure!(self.state.lock().is_none(), "TUN 虚拟网卡已在运行");
        Self::verify_prerequisites()
    }

    fn start(&self, ctx: Arc<EngineContext>) -> Result<()> {
        let mut guard = self.state.lock();
        ensure!(guard.is_none(), "TUN 虚拟网卡已在运行");
        Self::verify_prerequisites()?;

        let bypass_ips = Self::collect_bypass_ips(&ctx);
        let mut cfg = TunConfig::from_engine_params(&ctx.tun_name, ctx.tun_mtu, bypass_ips);
        let device = Self::open_platform_device(&cfg)?;
        cfg.outbound_guard = device.outbound_guard();
        let adapter_name = device.name().to_owned();

        let ctx_swap = Arc::new(ArcSwap::from(Arc::clone(&ctx)));
        let worker_ctx = Arc::clone(&ctx_swap);
        let (shutdown, rx) = watch::channel(false);
        let (ready_tx, ready_rx) = mpsc::sync_channel::<Result<()>>(1);
        let cfg_worker = cfg.clone();

        let thread = thread::Builder::new()
            .name("tun-smoltcp-worker".into())
            .spawn(move || {
                // This thread spends its life in the blocking smoltcp loop and
                // never drives the runtime, so upstream tasks need their own
                // workers; a current-thread runtime would never poll them.
                let runtime = match tokio::runtime::Builder::new_multi_thread()
                    .worker_threads(2)
                    .thread_name("tun-upstream")
                    .enable_all()
                    .max_blocking_threads(16)
                    .build()
                {
                    Ok(rt) => rt,
                    Err(err) => {
                        let _ = ready_tx.send(Err(err.into()));
                        return;
                    }
                };
                if ready_tx.send(Ok(())).is_ok() {
                    let handle = runtime.handle().clone();
                    stack::run_stack_loop(device, cfg_worker, worker_ctx, rx, handle);
                }
                runtime.shutdown_timeout(Duration::from_secs(1));
            })?;

        ready_rx.recv().context("TUN 协议栈线程初始化失败")??;

        ctx.telemetry.mem_logs().push(
            MemLogLevel::Info,
            MemLogCategory::Engine,
            "tun",
            format!(
                "Started TUN adapter '{adapter_name}' (MTU {}, IPv4 {}/{}, {} bypass routes)",
                cfg.mtu,
                cfg.ipv4_addr,
                cfg.ipv4_prefix,
                cfg.bypass_ips.len()
            ),
        );

        *guard = Some(RunningTun {
            ctx_swap,
            shutdown,
            thread,
            adapter_name,
        });
        Ok(())
    }

    fn replace_context(&self, ctx: Arc<EngineContext>) -> Result<()> {
        let guard = self.state.lock();
        let running = guard.as_ref().context("TUN 虚拟网卡尚未启动")?;
        ensure!(!running.thread.is_finished(), "TUN 工作线程已退出");
        running.ctx_swap.store(ctx);
        Ok(())
    }

    fn stop(&self) -> Result<()> {
        let Some(running) = self.state.lock().take() else {
            return Ok(());
        };
        let telemetry = running.ctx_swap.load().telemetry.clone();
        let name = running.adapter_name;
        let _ = running.shutdown.send(true);
        if running.thread.join().is_err() {
            telemetry.mem_logs().push(
                MemLogLevel::Error,
                MemLogCategory::Error,
                "tun",
                format!("TUN worker thread exited abnormally ({name})"),
            );
            bail!("TUN 协议栈线程异常退出");
        }
        telemetry.mem_logs().push(
            MemLogLevel::Info,
            MemLogCategory::Engine,
            "tun",
            format!("Stopped TUN adapter '{name}' and restored routes"),
        );
        Ok(())
    }
}
