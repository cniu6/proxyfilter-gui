//! L7: Zero-driver Windows Filtering Platform (WFP) native firewall engine.

pub mod compiler;
#[cfg_attr(not(any(windows, test)), allow(dead_code))]
pub mod programs;
#[cfg(windows)]
pub(crate) mod windows_wfp;

#[cfg(windows)]
use crate::os_compat::probe_host;
use crate::{EngineCapabilities, EngineContext, EngineStatus, TrafficEngine};
#[cfg(not(windows))]
use anyhow::bail;
#[cfg(windows)]
use anyhow::ensure;
use anyhow::Result;
use parking_lot::Mutex;
use proxyfilter_core::{EngineMode, ImplementationStage};
#[cfg(windows)]
use proxyfilter_core::{MemLogCategory, MemLogLevel};
use std::sync::Arc;

/// How often running programs are looked at for rules that name them without a
/// path, and the disk for programs a rule names that are not installed. Windows re-checks open connections when filters change, so a
/// connection a new program made in between is cut as well.
#[cfg(windows)]
const PROGRAM_POLL: std::time::Duration = std::time::Duration::from_secs(1);

#[cfg(windows)]
struct ActiveWfp {
    session: windows_wfp::WfpSession,
    ctx: Arc<EngineContext>,
    programs: programs::KnownPrograms,
    report: compiler::WfpCompileReport,
    installed_filters: usize,
}

#[cfg(windows)]
impl ActiveWfp {
    /// Bring the installed filters in line with the current policy and the
    /// programs known so far. Filters that would stay the same are left alone,
    /// unless a program they name has only now `appeared` on this machine.
    fn refresh(&mut self, what: &str, appeared: bool) -> Result<()> {
        let mut report = compiler::compile_wfp_specs(
            &self.ctx.rules.snapshot(),
            &self.ctx.dns_cfg.load(),
            self.ctx.protection.load().dns_ip_leak_protection,
            self_exe_path().as_deref(),
            self.programs.list(),
            self.ctx.stack.companion,
        );
        if self.ctx.stack.companion {
            report.drop_default_block();
            report.drop_leak_guards();
        }
        if appeared || report.specs != self.report.specs {
            self.installed_filters = self.session.apply_specs(&report.specs)?;
            self.ctx.telemetry.mem_logs().push(
                if report.truncated {
                    MemLogLevel::Warn
                } else {
                    MemLogLevel::Info
                },
                MemLogCategory::Engine,
                "wfp-firewall",
                format!(
                    "{what}: {} filters active (skipped {} rules that need a domain name, {} program patterns fit nothing seen yet, {} programs not installed yet, truncated={})",
                    self.installed_filters,
                    report.skipped_domain_rules,
                    report.unmatched_apps,
                    self.session.missing().len(),
                    report.truncated
                ),
            );
        }
        self.report = report;
        Ok(())
    }
}

#[cfg(windows)]
fn self_exe_path() -> Option<String> {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.to_str().map(ToOwned::to_owned))
}

/// Watches for programs that were not running, or not even installed, before.
#[cfg(windows)]
struct Watcher {
    stop: std::sync::mpsc::Sender<()>,
    thread: std::thread::JoinHandle<()>,
}

#[cfg(windows)]
impl Watcher {
    fn spawn(state: Arc<Mutex<Option<ActiveWfp>>>) -> Result<Self> {
        use std::sync::mpsc::{channel, RecvTimeoutError};
        let (stop, stopped) = channel::<()>();
        let thread = std::thread::Builder::new()
            .name("wfp-programs".into())
            .spawn(move || {
                while stopped.recv_timeout(PROGRAM_POLL) == Err(RecvTimeoutError::Timeout) {
                    let (follows, missing) = match &*state.lock() {
                        Some(active) => (
                            active.report.follows_programs,
                            active.session.missing().to_vec(),
                        ),
                        None => continue,
                    };
                    let appeared = windows_wfp::any_appeared(&missing);
                    if !follows && !appeared {
                        continue;
                    }
                    let running = if follows {
                        crate::process::list_running_processes()
                    } else {
                        Vec::new()
                    };
                    let mut guard = state.lock();
                    let Some(active) = guard.as_mut() else {
                        continue;
                    };
                    if active.programs.learn(running) || appeared {
                        let what = "Updated WFP filters for a new program";
                        if let Err(err) = active.refresh(what, appeared) {
                            tracing::warn!(%err, "WFP filters could not follow a new program");
                        }
                    }
                }
            })?;
        Ok(Self { stop, thread })
    }

    fn finish(self) {
        drop(self.stop);
        let _ = self.thread.join();
    }
}

/// Real zero-driver Windows WFP (Base Filtering Engine) firewall & leak-guard engine (L7).
///
/// Works on Windows 7–11 (x64 & ARM64) with Secure Boot & HVCI enabled because it uses
/// Microsoft's built-in `fwpuclnt.dll` user-mode RPC API with `FWPM_SESSION_FLAG_DYNAMIC`
/// (automatic kernel cleanup on process exit or crash).
pub struct WfpFirewallEngine {
    #[cfg(windows)]
    state: Arc<Mutex<Option<ActiveWfp>>>,
    #[cfg(windows)]
    watcher: Mutex<Option<Watcher>>,
    #[cfg(not(windows))]
    _state: Mutex<()>,
}

impl Default for WfpFirewallEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl WfpFirewallEngine {
    pub fn new() -> Self {
        Self {
            #[cfg(windows)]
            state: Arc::default(),
            #[cfg(windows)]
            watcher: Mutex::new(None),
            #[cfg(not(windows))]
            _state: Mutex::new(()),
        }
    }
}

impl Drop for WfpFirewallEngine {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

impl TrafficEngine for WfpFirewallEngine {
    fn mode(&self) -> EngineMode {
        EngineMode::WfpFirewall
    }

    fn name(&self) -> &'static str {
        "Windows WFP 原生无驱动防火墙 (BFE ALE)"
    }

    fn stage(&self) -> ImplementationStage {
        if cfg!(windows) {
            ImplementationStage::Real
        } else {
            ImplementationStage::PreRegisteredStub
        }
    }

    fn capabilities(&self) -> EngineCapabilities {
        EngineCapabilities {
            tcp: cfg!(windows),
            udp: cfg!(windows),
            process_attribution: cfg!(windows),
            requires_admin: true,
            requires_driver: false,
        }
    }

    fn status(&self) -> EngineStatus {
        #[cfg(windows)]
        {
            if self.state.lock().is_some() {
                EngineStatus::Running
            } else {
                EngineStatus::Stopped
            }
        }
        #[cfg(not(windows))]
        {
            EngineStatus::Stopped
        }
    }

    fn prepare(&self, _ctx: Arc<EngineContext>) -> Result<()> {
        #[cfg(windows)]
        {
            let env = probe_host(None);
            ensure!(
                env.is_elevated,
                "WFP 原生防火墙需要管理员权限（当前非管理员进程），请以管理员身份重新启动后启用"
            );
            ensure!(self.state.lock().is_none(), "WFP 防火墙会话已在运行");
            Ok(())
        }
        #[cfg(not(windows))]
        {
            bail!("Windows WFP 防火墙仅支持 Windows 7–11 平台")
        }
    }

    fn start(&self, ctx: Arc<EngineContext>) -> Result<()> {
        #[cfg(windows)]
        {
            let env = probe_host(None);
            ensure!(
                env.is_elevated,
                "WFP 原生防火墙需要管理员权限（当前非管理员进程），请以管理员身份重新启动后启用"
            );
            let mut guard = self.state.lock();
            ensure!(guard.is_none(), "WFP 防火墙会话已在运行");

            let mut programs = programs::KnownPrograms::default();
            programs.learn(crate::process::list_running_processes());
            let mut active = ActiveWfp {
                session: windows_wfp::WfpSession::open()?,
                ctx,
                programs,
                report: compiler::WfpCompileReport::default(),
                installed_filters: 0,
            };
            active.refresh("Started dynamic WFP BFE session", false)?;
            let watcher = Watcher::spawn(Arc::clone(&self.state))?;
            *guard = Some(active);
            drop(guard);
            *self.watcher.lock() = Some(watcher);
            Ok(())
        }
        #[cfg(not(windows))]
        {
            let _ = ctx;
            bail!("Windows WFP 防火墙仅支持 Windows 7–11 平台")
        }
    }

    fn replace_context(&self, ctx: Arc<EngineContext>) -> Result<()> {
        #[cfg(windows)]
        {
            let mut guard = self.state.lock();
            let active = guard
                .as_mut()
                .ok_or_else(|| anyhow::anyhow!("WFP 防火墙会话尚未启动"))?;
            let previous = std::mem::replace(&mut active.ctx, ctx);
            if let Err(err) = active.refresh("Atomically reloaded WFP filters", false) {
                active.ctx = previous;
                return Err(err);
            }
            Ok(())
        }
        #[cfg(not(windows))]
        {
            let _ = ctx;
            bail!("Windows WFP 防火墙仅支持 Windows 7–11 平台")
        }
    }

    fn on_rules_reloaded(&self, _rule_version: u64) -> Result<()> {
        #[cfg(windows)]
        {
            let mut guard = self.state.lock();
            let Some(active) = guard.as_mut() else {
                return Ok(());
            };
            active.refresh("Hot-reloaded WFP BFE filters after rule change", false)
        }
        #[cfg(not(windows))]
        {
            Ok(())
        }
    }

    fn stop(&self) -> Result<()> {
        #[cfg(windows)]
        {
            if let Some(watcher) = self.watcher.lock().take() {
                watcher.finish();
            }
            if let Some(active) = self.state.lock().take() {
                let count = active.installed_filters;
                let telemetry = active.ctx.telemetry.clone();
                drop(active);
                telemetry.mem_logs().push(
                    MemLogLevel::Info,
                    MemLogCategory::Engine,
                    "wfp-firewall",
                    format!("Stopped WFP dynamic session ({count} filters purged by BFE)"),
                );
            }
            Ok(())
        }
        #[cfg(not(windows))]
        {
            Ok(())
        }
    }
}
