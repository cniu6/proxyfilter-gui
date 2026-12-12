pub mod direct_nic;
pub mod hook;
pub mod loop_guard;
pub mod mixed;
pub mod nic;
pub mod platform;
pub mod process;
pub mod registry;
pub mod tun;
pub mod wfp;
pub mod windivert_engine;

use anyhow::Result;
use arc_swap::ArcSwap;
use proxyfiter_core::{
    AdvancedProtectionConfig, DnsAndLeakConfig, EngineMode, ImplementationStage, RuleEngine,
    TelemetryStore,
};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

pub use loop_guard::{LoopCheckDecision, LoopGuard, OutboundFiveTuple};
pub use nic::{
    bind_tcp_interface, bind_udp_interface, list_system_interfaces, try_list_system_interfaces,
};
pub use platform::{current_platform, PlatformCapabilities, PlatformHooks, PlatformState};
pub use process::{
    current_process_rss_kb, list_running_processes, lookup_tcp_peer, RunningProcessInfo,
};
pub use registry::{EngineDescriptor, EngineRegistry};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EngineCapabilities {
    pub tcp: bool,
    pub udp: bool,
    pub process_attribution: bool,
    pub anti_cheat_safe: bool,
    pub zero_drop_on_exit: bool,
    pub requires_admin: bool,
    pub requires_driver: bool,
    pub notes: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum EngineStatus {
    Stopped,
    Running,
    StubReady,
    Degraded,
}

pub struct EngineContext {
    pub rules: Arc<RuleEngine>,
    pub telemetry: Arc<TelemetryStore>,
    pub loop_guard: Arc<LoopGuard>,
    pub dns_cfg: Arc<ArcSwap<DnsAndLeakConfig>>,
    pub protection: Arc<ArcSwap<AdvancedProtectionConfig>>,
    pub mixed_listen_addr: String,
    pub tun_name: String,
    pub tun_mtu: u16,
}

pub trait TrafficEngine: Send + Sync {
    fn mode(&self) -> EngineMode;
    fn name(&self) -> &'static str;
    fn stage(&self) -> ImplementationStage;
    fn capabilities(&self) -> EngineCapabilities;
    fn status(&self) -> EngineStatus;
    /// Reserve resources without accepting traffic. `stop()` also releases a reservation.
    /// Engines without resources to reserve can retain the default no-op.
    fn prepare(&self, _ctx: Arc<EngineContext>) -> Result<()> {
        Ok(())
    }
    fn start(&self, ctx: Arc<EngineContext>) -> Result<()>;
    fn stop(&self) -> Result<()>;
    fn on_rules_reloaded(&self, _rule_version: u64) -> Result<()> {
        Ok(())
    }
}

pub fn create_engine(mode: EngineMode) -> Arc<dyn TrafficEngine> {
    EngineRegistry::with_defaults().create(mode)
}

pub fn all_engine_descriptors() -> Vec<EngineDescriptor> {
    EngineRegistry::with_defaults().descriptors()
}
