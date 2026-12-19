//! L7: Zero-driver Windows Filtering Platform (WFP) native firewall engine.
//! The kernel callout redirect lives in `redirect::wfp_redirect`.

pub mod compiler;
#[cfg(windows)]
mod windows_wfp;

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

#[cfg(windows)]
struct ActiveWfp {
    session: windows_wfp::WfpSession,
    ctx: Arc<EngineContext>,
    installed_filters: usize,
}

/// Real zero-driver Windows WFP (Base Filtering Engine) firewall & leak-guard engine (L7).
///
/// Works on Windows 7–11 (x64 & ARM64) with Secure Boot & HVCI enabled because it uses
/// Microsoft's built-in `fwpuclnt.dll` user-mode RPC API with `FWPM_SESSION_FLAG_DYNAMIC`
/// (automatic kernel cleanup on process exit or crash).
pub struct WfpFirewallEngine {
    #[cfg(windows)]
    state: Mutex<Option<ActiveWfp>>,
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
            state: Mutex::new(None),
            #[cfg(not(windows))]
            _state: Mutex::new(()),
        }
    }

    #[cfg(windows)]
    fn self_exe_path() -> Option<String> {
        std::env::current_exe()
            .ok()
            .and_then(|p| p.to_str().map(ToOwned::to_owned))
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

            let mut session = windows_wfp::WfpSession::open()?;
            let snapshot = ctx.rules.snapshot();
            let dns = ctx.dns_cfg.load_full();
            let protect = ctx.protection.load_full();
            let report = compiler::compile_wfp_specs(
                &snapshot,
                &dns,
                protect.dns_ip_leak_protection,
                Self::self_exe_path().as_deref(),
            );
            let installed = session.apply_specs(&report.specs)?;

            let level = if report.truncated {
                MemLogLevel::Warn
            } else {
                MemLogLevel::Info
            };
            ctx.telemetry.mem_logs().push(
                level,
                MemLogCategory::Engine,
                "wfp-firewall",
                format!(
                    "Started dynamic WFP BFE session: installed {installed} filters (skipped {} domain-only/mixed rules, {} wildcard apps, truncated={})",
                    report.skipped_domain_rules, report.skipped_wildcard_apps, report.truncated
                ),
            );
            *guard = Some(ActiveWfp {
                session,
                ctx,
                installed_filters: installed,
            });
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
            let snapshot = ctx.rules.snapshot();
            let dns = ctx.dns_cfg.load_full();
            let protect = ctx.protection.load_full();
            let report = compiler::compile_wfp_specs(
                &snapshot,
                &dns,
                protect.dns_ip_leak_protection,
                Self::self_exe_path().as_deref(),
            );
            let installed = active.session.apply_specs(&report.specs)?;
            active.installed_filters = installed;
            active.ctx = ctx;
            active.ctx.telemetry.mem_logs().push(
                if report.truncated {
                    MemLogLevel::Warn
                } else {
                    MemLogLevel::Info
                },
                MemLogCategory::Engine,
                "wfp-firewall",
                format!(
                    "Atomically reloaded WFP filters: {installed} active (truncated={})",
                    report.truncated
                ),
            );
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
            let snapshot = active.ctx.rules.snapshot();
            let dns = active.ctx.dns_cfg.load_full();
            let protect = active.ctx.protection.load_full();
            let report = compiler::compile_wfp_specs(
                &snapshot,
                &dns,
                protect.dns_ip_leak_protection,
                Self::self_exe_path().as_deref(),
            );
            let installed = active.session.apply_specs(&report.specs)?;
            active.installed_filters = installed;
            active.ctx.telemetry.mem_logs().push(
                if report.truncated {
                    MemLogLevel::Warn
                } else {
                    MemLogLevel::Info
                },
                MemLogCategory::Engine,
                "wfp-firewall",
                format!(
                    "Hot-reloaded WFP BFE filters after rule change: {installed} active (truncated={})",
                    report.truncated
                ),
            );
            Ok(())
        }
        #[cfg(not(windows))]
        {
            Ok(())
        }
    }

    fn stop(&self) -> Result<()> {
        #[cfg(windows)]
        {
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
