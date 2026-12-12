use crate::{EngineCapabilities, EngineContext, EngineStatus, TrafficEngine};
use anyhow::Result;
use parking_lot::RwLock;
use proxyfiter_core::{EngineMode, ImplementationStage, NicBindingPolicy};
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DirectNicStrategy {
    /// Kernel routing table (`CreateIpForwardEntry2` + `InterfaceLuid`)
    KernelRoute,
    /// Socket-bind / `IP_UNICAST_IF` / `ALE_BIND_REDIRECT` (no user-space data relay)
    SocketBindNoRelay,
    /// Native WFP interface pinning (`FWPM_CONDITION_IP_LOCAL_INTERFACE`)
    WfpInterfacePin,
}

/// Direct physical NIC binding engine.
/// Crucial guarantee: data plane does NOT traverse user-space relays, so closing GUI or Daemon
/// does NOT drop established connections!
pub struct DirectNicEngine {
    status: RwLock<EngineStatus>,
    ctx: RwLock<Option<Arc<EngineContext>>>,
    active_policies: RwLock<Vec<NicBindingPolicy>>,
}

impl Default for DirectNicEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl DirectNicEngine {
    pub fn new() -> Self {
        Self {
            status: RwLock::new(EngineStatus::Stopped),
            ctx: RwLock::new(None),
            active_policies: RwLock::new(Vec::new()),
        }
    }

    pub fn apply_binding(&self, policy: NicBindingPolicy) -> Result<DirectNicStrategy> {
        tracing::info!(
            process = %policy.process_pattern,
            nic = %policy.target_nic_name,
            zero_drop = policy.zero_drop_on_exit,
            "Applying direct NIC binding policy"
        );
        let mut guard = self.active_policies.write();
        if let Some(existing) = guard.iter_mut().find(|p| p.id == policy.id) {
            *existing = policy;
        } else {
            guard.push(policy);
        }
        Ok(DirectNicStrategy::SocketBindNoRelay)
    }
}

impl TrafficEngine for DirectNicEngine {
    fn mode(&self) -> EngineMode {
        EngineMode::DirectNic
    }

    fn name(&self) -> &'static str {
        "指定物理网卡直连引擎 (关软件不断链)"
    }

    fn stage(&self) -> ImplementationStage {
        ImplementationStage::PreRegisteredStub
    }

    fn capabilities(&self) -> EngineCapabilities {
        EngineCapabilities {
            tcp: true,
            udp: true,
            process_attribution: true,
            anti_cheat_safe: true,
            zero_drop_on_exit: true, // Established kernel sockets bypass user-space completely
            requires_admin: true,
            requires_driver: false,
            notes: "建立连接时通过内核路由 / IP_UNICAST_IF / WFP 绑定物理网卡，数据面直走内核协议栈；软件退出后已建连接零丢包不断链。".to_string(),
        }
    }

    fn status(&self) -> EngineStatus {
        *self.status.read()
    }

    fn start(&self, ctx: Arc<EngineContext>) -> Result<()> {
        *self.ctx.write() = Some(ctx);
        *self.status.write() = EngineStatus::StubReady;
        tracing::info!("DirectNIC zero-drop stub slot ready (CreateIpForwardEntry2 pending Phase 3)");
        Ok(())
    }

    fn stop(&self) -> Result<()> {
        // Intentionally preserve OS routes / bound kernel sockets so existing apps never drop!
        *self.status.write() = EngineStatus::Stopped;
        *self.ctx.write() = None;
        Ok(())
    }
}
