#[cfg(not(target_arch = "wasm32"))]
use crate::redirect::{specs, RedirectEngine};
#[cfg(target_arch = "wasm32")]
use crate::EngineCapabilities;
#[cfg(not(target_arch = "wasm32"))]
use crate::{direct_nic, mixed, tun, wfp, windivert_engine, EngineCapabilities, TrafficEngine};
use proxyfilter_core::{EngineMode, ImplementationStage};
use std::collections::HashMap;
use std::sync::Arc;

#[cfg(test)]
mod tests;

#[cfg(not(target_arch = "wasm32"))]
/// A constructor must return the same engine mode as its registration key.
pub type EngineFactory = Box<dyn Fn() -> Arc<dyn TrafficEngine> + Send + Sync>;

/// Current build capabilities for a single registered routing mode.
#[derive(Debug, Clone, serde::Serialize)]
#[cfg_attr(target_arch = "wasm32", derive(serde::Deserialize))]
pub struct EngineDescriptor {
    pub mode: EngineMode,
    #[cfg_attr(target_arch = "wasm32", serde(deserialize_with = "crate::leaked"))]
    pub name: crate::Word,
    pub stage: ImplementationStage,
    pub capabilities: EngineCapabilities,
}

#[cfg(not(target_arch = "wasm32"))]
/// Pluggable engine registry enabling non-breaking engine additions/replacements
/// without sprawling `match EngineMode` blocks across UI or core callers.
pub struct EngineRegistry {
    order: Vec<EngineMode>,
    factories: HashMap<EngineMode, EngineFactory>,
}

#[cfg(not(target_arch = "wasm32"))]
impl Default for EngineRegistry {
    fn default() -> Self {
        Self::with_defaults()
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl EngineRegistry {
    /// An empty registry has no implicit default engine.
    pub fn empty() -> Self {
        Self {
            order: Vec::new(),
            factories: HashMap::new(),
        }
    }

    /// Registers all 13 built-in routing/interception engines in canonical display order.
    pub fn with_defaults() -> Self {
        let mut reg = Self::empty();
        reg.register(EngineMode::MixedInbound, || {
            Arc::new(mixed::MixedInboundEngine::new())
        });
        reg.register(EngineMode::WinDivert, || {
            Arc::new(windivert_engine::WinDivertEngine::new())
        });
        reg.register(EngineMode::NdisFilter, || {
            Arc::new(windivert_engine::WinDivertEngine::ndis())
        });
        reg.register(EngineMode::Tun, || Arc::new(tun::TunEngine::new()));
        reg.register(EngineMode::NftRedirect, || {
            Arc::new(RedirectEngine::new(&specs::NFT))
        });
        reg.register(EngineMode::EbpfRedirect, || {
            Arc::new(RedirectEngine::new(&specs::EBPF))
        });
        reg.register(EngineMode::PfRedirect, || {
            Arc::new(RedirectEngine::new(&specs::PF))
        });
        reg.register(EngineMode::NetworkExtension, || {
            Arc::new(RedirectEngine::new(&specs::NE))
        });
        reg.register(EngineMode::WfpCalloutRedirect, || {
            Arc::new(RedirectEngine::new(&specs::WFP))
        });
        reg.register(EngineMode::ProcessHook, || {
            Arc::new(RedirectEngine::new(&specs::INJECT))
        });
        reg.register(EngineMode::WfpFirewall, || {
            Arc::new(wfp::WfpFirewallEngine::new())
        });
        reg.register(EngineMode::DirectNic, || {
            Arc::new(direct_nic::DirectNicEngine::new())
        });
        reg.register(EngineMode::Gateway, || {
            Arc::new(RedirectEngine::new(&specs::GATEWAY))
        });
        reg
    }

    /// Install or replace a factory without changing its display position.
    pub fn register<F>(&mut self, mode: EngineMode, factory: F)
    where
        F: Fn() -> Arc<dyn TrafficEngine> + Send + Sync + 'static,
    {
        if !self.order.contains(&mode) {
            self.order.push(mode);
        }
        self.factories.insert(mode, Box::new(factory));
    }

    /// Construct exactly the requested mode or report a registration error.
    /// A valid registration is not a guarantee of an implemented data plane.
    pub fn try_create(&self, mode: EngineMode) -> anyhow::Result<Arc<dyn TrafficEngine>> {
        let factory = self
            .factories
            .get(&mode)
            .ok_or_else(|| anyhow::anyhow!("引擎未注册：{mode:?}"))?;
        let engine = factory();
        anyhow::ensure!(
            engine.mode() == mode,
            "引擎注册与工厂返回的模式不符：{mode:?}"
        );
        Ok(engine)
    }

    /// Describe registered modes in stable order.
    pub fn descriptors(&self) -> Vec<EngineDescriptor> {
        self.order
            .iter()
            .filter_map(|mode| self.try_create(*mode).ok())
            .map(|engine| EngineDescriptor {
                mode: engine.mode(),
                name: engine.name(),
                stage: engine.stage(),
                capabilities: engine.capabilities(),
            })
            .collect()
    }
}
