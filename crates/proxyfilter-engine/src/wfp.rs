//! L7: Zero-driver Windows Filtering Platform (WFP) native firewall engine, and
//! L6: Honest `PreRegisteredStub` for kernel WFP Callout redirection.

pub mod compiler;
#[cfg(windows)]
mod windows_wfp;

use crate::os_compat::{assess_engine, probe_host};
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

    /// Number of currently installed dynamic BFE filters (0 when stopped).
    pub fn installed_filter_count(&self) -> usize {
        #[cfg(windows)]
        {
            self.state
                .lock()
                .as_ref()
                .map(|a| a.installed_filters)
                .unwrap_or(0)
        }
        #[cfg(not(windows))]
        {
            0
        }
    }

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
            anti_cheat_safe: true,
            zero_drop_on_exit: true,
            requires_admin: true,
            requires_driver: false,
            notes: "零内核驱动：直接通过 Windows Base Filtering Engine (FWPM_SESSION_FLAG_DYNAMIC) 在 ALE_AUTH_CONNECT V4/V6 下发应用/CIDR/端口阻断与 QUIC/IPv6 防泄漏规则；支持 Windows 7–11 (x64/ARM64) 且完全兼容 Secure Boot 与 HVCI，进程退出或崩溃后内核自动清除所有筛选器。".to_owned(),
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
            let report =
                compiler::compile_wfp_specs(&snapshot, &dns, Self::self_exe_path().as_deref());
            let installed = session.apply_specs(&report.specs)?;

            ctx.telemetry.mem_logs().push(
                MemLogLevel::Info,
                MemLogCategory::Engine,
                "wfp-firewall",
                format!(
                    "Started dynamic WFP BFE session: installed {installed} filters (skipped {} domain-only rules, {} wildcard apps)",
                    report.skipped_domain_rules, report.skipped_wildcard_apps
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
            let report =
                compiler::compile_wfp_specs(&snapshot, &dns, Self::self_exe_path().as_deref());
            let installed = active.session.apply_specs(&report.specs)?;
            active.installed_filters = installed;
            active.ctx = ctx;
            active.ctx.telemetry.mem_logs().push(
                MemLogLevel::Info,
                MemLogCategory::Engine,
                "wfp-firewall",
                format!("Atomically reloaded WFP filters: {installed} active"),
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
            let report =
                compiler::compile_wfp_specs(&snapshot, &dns, Self::self_exe_path().as_deref());
            let installed = active.session.apply_specs(&report.specs)?;
            active.installed_filters = installed;
            active.ctx.telemetry.mem_logs().push(
                MemLogLevel::Info,
                MemLogCategory::Engine,
                "wfp-firewall",
                format!("Hot-reloaded WFP BFE filters after rule change: {installed} active"),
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

/// L6: Honest `PreRegisteredStub` for EV/WHQL-signed kernel WFP Callout redirection.
///
/// Never loads unsigned `.sys` kernel drivers or simulates redirection.
pub struct WfpCalloutRedirectEngine {
    status: Mutex<EngineStatus>,
}

impl Default for WfpCalloutRedirectEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl WfpCalloutRedirectEngine {
    pub fn new() -> Self {
        Self {
            status: Mutex::new(EngineStatus::Stopped),
        }
    }

    fn diagnostic_error(&self) -> anyhow::Error {
        let env = probe_host(None);
        let readiness = assess_engine(EngineMode::WfpCalloutRedirect, &env);
        std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            format!(
                "WFP Callout 内核重定向需要经过 EV 证书签名与微软 WHQL/HLK 认证的 .sys 驱动 ({} · {})。{}。请优先使用 L5 TUN 虚拟网卡、L7 WFP 无驱动防火墙或 L8 WinDivert。",
                env.os_version, env.arch, readiness.reason
            ),
        )
        .into()
    }
}

impl TrafficEngine for WfpCalloutRedirectEngine {
    fn mode(&self) -> EngineMode {
        EngineMode::WfpCalloutRedirect
    }

    fn name(&self) -> &'static str {
        "Windows WFP Callout 内核重定向（需 EV/WHQL 签名驱动）"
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
            requires_admin: true,
            requires_driver: true,
            notes: "内核态 ALE_CONNECT_REDIRECT Callout 需要独立 C/WDK .sys 驱动并通过微软 Partner Center Attestation/WHQL 签名（Windows 10/11 Secure Boot + HVCI 硬性要求）。本版本保持诚实预留，透明分流请使用 L5 TUN 或 L8 WinDivert，内核阻断请使用 L7 WFP 无驱动防火墙。".to_owned(),
        }
    }

    fn status(&self) -> EngineStatus {
        *self.status.lock()
    }

    fn prepare(&self, _ctx: Arc<EngineContext>) -> Result<()> {
        Err(self.diagnostic_error())
    }

    fn start(&self, _ctx: Arc<EngineContext>) -> Result<()> {
        *self.status.lock() = EngineStatus::StubReady;
        Err(self.diagnostic_error())
    }

    fn stop(&self) -> Result<()> {
        *self.status.lock() = EngineStatus::Stopped;
        Ok(())
    }
}
