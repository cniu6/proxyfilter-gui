use crate::{EngineCapabilities, EngineContext, EngineStatus, TrafficEngine};
use anyhow::Result;
use parking_lot::RwLock;
use proxyfiter_core::{EngineMode, ImplementationStage};
use std::sync::Arc;

/// Native Windows Filtering Platform (WFP) firewall + interface pinning.
/// User-mode WFP API (`Fwpm*`) requires zero 3rd-party kernel drivers and is 100% anti-cheat safe.
pub struct WfpFirewallEngine {
    status: RwLock<EngineStatus>,
    ctx: RwLock<Option<Arc<EngineContext>>>,
}

impl Default for WfpFirewallEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl WfpFirewallEngine {
    pub fn new() -> Self {
        Self {
            status: RwLock::new(EngineStatus::Stopped),
            ctx: RwLock::new(None),
        }
    }
}

impl TrafficEngine for WfpFirewallEngine {
    fn mode(&self) -> EngineMode {
        EngineMode::WfpFirewall
    }

    fn name(&self) -> &'static str {
        "Windows WFP 原生防火墙与接口隔离"
    }

    fn stage(&self) -> ImplementationStage {
        ImplementationStage::PreRegisteredStub
    }

    fn capabilities(&self) -> EngineCapabilities {
        EngineCapabilities {
            tcp: true,
            udp: true,
            process_attribution: true,
            anti_cheat_safe: true,   // Uses Microsoft inbox BFE/WFP engine
            zero_drop_on_exit: true, // Persistent WFP sublayer filters remain active
            requires_admin: true,
            requires_driver: false, // User-mode Fwpm* needs no driver; ALE redirect needs signed callout
            notes: "调用系统原生 WFP 引擎实现按进程 Permit/Block 与网卡隔离；完全兼容反作弊。透明重定向需配合签名 Callout 驱动。".to_string(),
        }
    }

    fn status(&self) -> EngineStatus {
        *self.status.read()
    }

    fn start(&self, ctx: Arc<EngineContext>) -> Result<()> {
        *self.ctx.write() = Some(ctx);
        *self.status.write() = EngineStatus::StubReady;
        tracing::info!("Windows WFP firewall stub slot ready (FwpmFilterAdd0 pending Phase 3)");
        Ok(())
    }

    fn stop(&self) -> Result<()> {
        *self.status.write() = EngineStatus::Stopped;
        *self.ctx.write() = None;
        Ok(())
    }
}

/// Proxifier v4 style kernel WFP Callout driver (`ALE_CONNECT_REDIRECT_V4/V6` + `ALE_BIND_REDIRECT_V4/V6`).
/// Captures UWP, Windows Services, WSL, and Chrome CIG sandbox processes without DLL injection.
pub struct WfpCalloutRedirectEngine {
    status: RwLock<EngineStatus>,
    ctx: RwLock<Option<Arc<EngineContext>>>,
}

impl Default for WfpCalloutRedirectEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl WfpCalloutRedirectEngine {
    pub fn new() -> Self {
        Self {
            status: RwLock::new(EngineStatus::Stopped),
            ctx: RwLock::new(None),
        }
    }
}

impl TrafficEngine for WfpCalloutRedirectEngine {
    fn mode(&self) -> EngineMode {
        EngineMode::WfpCalloutRedirect
    }

    fn name(&self) -> &'static str {
        "WFP Callout 内核连接重定向 (Proxifier v4 路线)"
    }

    fn stage(&self) -> ImplementationStage {
        ImplementationStage::PreRegisteredStub
    }

    fn capabilities(&self) -> EngineCapabilities {
        EngineCapabilities {
            tcp: true,
            udp: true,
            process_attribution: true,
            anti_cheat_safe: true, // With EV/WHQL signature; note some strict anti-cheats block any redirect
            zero_drop_on_exit: true, // When configured in ALE_BIND_REDIRECT direct-NIC mode
            requires_admin: true,
            requires_driver: true, // Requires EV/WHQL-signed .sys callout driver
            notes: "Proxifier v4 核心方案：无需进程注入即可接管 UWP/系统服务/Chrome CIG 沙箱流量；正式发布需配合 EV/WHQL 签名 Callout 驱动。".to_string(),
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
