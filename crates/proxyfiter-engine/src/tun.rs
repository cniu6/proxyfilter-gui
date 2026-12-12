use crate::{EngineCapabilities, EngineContext, EngineStatus, TrafficEngine};
use anyhow::Result;
use parking_lot::RwLock;
use proxyfiter_core::{EngineMode, ImplementationStage};
use std::sync::Arc;

/// Virtual TUN adapter (wintun on Windows / utun on macOS / tun on Linux) + smoltcp userspace TCP/IP.
/// Supports full TCP + UDP/QUIC + DNS hijack without DLL injection.
pub struct TunEngine {
    status: RwLock<EngineStatus>,
    ctx: RwLock<Option<Arc<EngineContext>>>,
}

impl Default for TunEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl TunEngine {
    pub fn new() -> Self {
        Self {
            status: RwLock::new(EngineStatus::Stopped),
            ctx: RwLock::new(None),
        }
    }
}

impl TrafficEngine for TunEngine {
    fn mode(&self) -> EngineMode {
        EngineMode::Tun
    }

    fn name(&self) -> &'static str {
        "TUN + smoltcp 用户态协议栈"
    }

    fn stage(&self) -> ImplementationStage {
        ImplementationStage::PreRegisteredStub
    }

    fn capabilities(&self) -> EngineCapabilities {
        EngineCapabilities {
            tcp: true,
            udp: true,
            process_attribution: true, // via GetExtendedTcpTable/UdpTable + ETW socket cache
            anti_cheat_safe: true,     // no process memory injection; note some games block VPN routes
            zero_drop_on_exit: false,  // virtual adapter tears down when daemon exits
            requires_admin: true,
            requires_driver: true,     // wintun.dll
            notes: "跨平台支持 TCP/UDP/QUIC；配合 ETW/Socket 表实现按进程分流，但关闭引擎会重建路由导致 TUN 连接中断。".to_string(),
        }
    }

    fn status(&self) -> EngineStatus {
        *self.status.read()
    }

    fn start(&self, ctx: Arc<EngineContext>) -> Result<()> {
        *self.ctx.write() = Some(ctx);
        *self.status.write() = EngineStatus::StubReady;
        tracing::info!("TUN engine stub slot ready (wintun/smoltcp bridge pending Phase 2)");
        Ok(())
    }

    fn stop(&self) -> Result<()> {
        *self.status.write() = EngineStatus::Stopped;
        *self.ctx.write() = None;
        Ok(())
    }
}
