use crate::{EngineCapabilities, EngineContext, EngineStatus, TrafficEngine};
use anyhow::Result;
use parking_lot::RwLock;
use proxyfiter_core::{EngineMode, ImplementationStage};
use std::sync::Arc;

/// ProxyBridge-style transparent TCP/UDP interception via WinDivert (NETWORK + SOCKET/FLOW layers).
/// Avoids DLL injection completely, providing exact kernel PID attribution.
pub struct WinDivertEngine {
    status: RwLock<EngineStatus>,
    ctx: RwLock<Option<Arc<EngineContext>>>,
}

impl Default for WinDivertEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl WinDivertEngine {
    pub fn new() -> Self {
        Self {
            status: RwLock::new(EngineStatus::Stopped),
            ctx: RwLock::new(None),
        }
    }
}

impl TrafficEngine for WinDivertEngine {
    fn mode(&self) -> EngineMode {
        EngineMode::WinDivert
    }

    fn name(&self) -> &'static str {
        "WinDivert 透明流量引擎 (ProxyBridge 路线)"
    }

    fn stage(&self) -> ImplementationStage {
        ImplementationStage::PreRegisteredStub
    }

    fn capabilities(&self) -> EngineCapabilities {
        EngineCapabilities {
            tcp: true,
            udp: true,
            process_attribution: true,
            anti_cheat_safe: false, // Kernel anti-cheats (EAC/Vanguard/ACE) flag WinDivert.sys
            zero_drop_on_exit: false, // Loopback relay stops if daemon exits
            requires_admin: true,
            requires_driver: true, // WinDivert.dll + WinDivert64.sys
            notes: "无 DLL 注入即可透明拦截任意进程 TCP/UDP；强内核反作弊游戏请切换为 DirectNIC/WFP 模式或加入绕过白名单。".to_string(),
        }
    }

    fn status(&self) -> EngineStatus {
        *self.status.read()
    }

    fn start(&self, ctx: Arc<EngineContext>) -> Result<()> {
        *self.ctx.write() = Some(ctx);
        *self.status.write() = EngineStatus::StubReady;
        tracing::info!("WinDivert engine stub slot ready (WinDivert driver binding pending Phase 2)");
        Ok(())
    }

    fn stop(&self) -> Result<()> {
        *self.status.write() = EngineStatus::Stopped;
        *self.ctx.write() = None;
        Ok(())
    }
}
