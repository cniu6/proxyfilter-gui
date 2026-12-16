//! L3: Honest `PreRegisteredStub` for Winsock / process-level API hooking.
//!
//! Never injects DLLs into third-party processes or modifies Windows Winsock LSP.
//! Provides live host compatibility diagnostics explaining why modern Windows 10/11
//! security mitigations (PPL, ACG, CFG, CIG, anti-cheat) supersede DLL hooks in favor
//! of L1 Mixed, L2 System Proxy, L4 DirectNic, L5 TUN, L7 WFP, and L8 WinDivert.

use crate::os_compat::{assess_engine, probe_host};
use crate::{EngineCapabilities, EngineContext, EngineStatus, TrafficEngine};
use anyhow::Result;
use parking_lot::Mutex;
use proxyfilter_core::{EngineMode, ImplementationStage};
use std::sync::Arc;

pub struct WinsockHookEngine {
    status: Mutex<EngineStatus>,
}

impl Default for WinsockHookEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl WinsockHookEngine {
    pub fn new() -> Self {
        Self {
            status: Mutex::new(EngineStatus::Stopped),
        }
    }

    fn diagnostic_error(&self) -> anyhow::Error {
        let env = probe_host(None);
        let readiness = assess_engine(EngineMode::WinsockHook, &env);
        std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            format!(
                "Winsock Hook / DLL 注入模式在本版本保持诚实预留 ({} · {})。{}。请改用无注入方案：L1 Mixed / L2 系统代理 / L4 网卡绑定 / L5 TUN / L7 WFP / L8 WinDivert。",
                env.os_version, env.arch, readiness.reason
            ),
        )
        .into()
    }
}

impl TrafficEngine for WinsockHookEngine {
    fn mode(&self) -> EngineMode {
        EngineMode::WinsockHook
    }

    fn name(&self) -> &'static str {
        "Winsock Hook 进程注入（已弃用 / 诚实预留）"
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
            notes: "微软自 Windows 8 起弃用 Winsock LSP，且 Windows 10/11 的 PPL/ACG/CIG 沙箱与内核反作弊（EAC/BattlEye/Vanguard/ACE）会直接拦截进程注入。本版本不加载或注入任何外部 DLL，建议使用 L5 TUN、L7 WFP 或 L8 WinDivert。".to_owned(),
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
