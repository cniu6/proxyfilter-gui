use crate::{EngineCapabilities, EngineContext, EngineStatus, TrafficEngine};
use anyhow::Result;
use parking_lot::RwLock;
use proxyfiter_core::{EngineMode, ImplementationStage};
use std::sync::Arc;

/// Lightweight user-mode Winsock API hook (`connect` / `bind` / `WSAConnect` + `IP_UNICAST_IF`).
/// Useful for non-anti-cheat tools without requiring Administrator privileges or kernel drivers.
pub struct WinsockHookEngine {
    status: RwLock<EngineStatus>,
    ctx: RwLock<Option<Arc<EngineContext>>>,
}

impl Default for WinsockHookEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl WinsockHookEngine {
    pub fn new() -> Self {
        Self {
            status: RwLock::new(EngineStatus::Stopped),
            ctx: RwLock::new(None),
        }
    }
}

impl TrafficEngine for WinsockHookEngine {
    fn mode(&self) -> EngineMode {
        EngineMode::WinsockHook
    }

    fn name(&self) -> &'static str {
        "Winsock Hook / ForceBindIP 轻量方案"
    }

    fn stage(&self) -> ImplementationStage {
        ImplementationStage::PreRegisteredStub
    }

    fn capabilities(&self) -> EngineCapabilities {
        EngineCapabilities {
            tcp: true,
            udp: true,
            process_attribution: true,
            anti_cheat_safe: false, // DLL injection triggers anti-cheat memory guards
            zero_drop_on_exit: true, // When hooking IP_UNICAST_IF only, sockets stay bound directly in kernel
            requires_admin: false,
            requires_driver: false,
            notes: "免驱动注入 WS2_32.dll (connect/WSAConnect/bind + IP_UNICAST_IF)；注意 Chrome/Edge CIG 沙箱会阻止未签名 DLL 注入，Go 直连 syscall 与反作弊游戏不适用。".to_string(),
        }
    }

    fn status(&self) -> EngineStatus {
        *self.status.read()
    }

    fn start(&self, ctx: Arc<EngineContext>) -> Result<()> {
        *self.ctx.write() = Some(ctx);
        *self.status.write() = EngineStatus::StubReady;
        Ok(())
    }

    fn stop(&self) -> Result<()> {
        *self.status.write() = EngineStatus::Stopped;
        *self.ctx.write() = None;
        Ok(())
    }
}
