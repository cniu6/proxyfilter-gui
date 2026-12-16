use crate::redirect::{specs, RedirectEngine};
use crate::{
    direct_nic, hook, mixed, tun, wfp, windivert_engine, EngineCapabilities, TrafficEngine,
};
use proxyfilter_core::{EngineMode, ImplementationStage};
use std::collections::HashMap;
use std::sync::Arc;

pub(crate) mod reserved;

#[cfg(test)]
mod tests;

/// A constructor must return the same engine mode as its registration key.
pub type EngineFactory = Box<dyn Fn() -> Arc<dyn TrafficEngine> + Send + Sync>;

/// Current build capabilities for a single registered routing mode.
#[derive(Debug, Clone)]
pub struct EngineDescriptor {
    pub mode: EngineMode,
    pub name: &'static str,
    pub stage: ImplementationStage,
    pub capabilities: EngineCapabilities,
}

/// Pluggable engine registry enabling non-breaking engine additions/replacements
/// without sprawling `match EngineMode` blocks across UI or core callers.
pub struct EngineRegistry {
    order: Vec<EngineMode>,
    factories: HashMap<EngineMode, EngineFactory>,
}

impl Default for EngineRegistry {
    fn default() -> Self {
        Self::with_defaults()
    }
}

impl EngineRegistry {
    /// An empty registry has no implicit default engine.
    pub fn empty() -> Self {
        Self {
            order: Vec::new(),
            factories: HashMap::new(),
        }
    }

    /// Registers all 12 built-in routing/interception engines in canonical display order.
    pub fn with_defaults() -> Self {
        let mut reg = Self::empty();
        reg.register(EngineMode::MixedInbound, || {
            Arc::new(mixed::MixedInboundEngine::new())
        });
        reg.register(EngineMode::SystemProxyPac, || {
            Arc::new(mixed::SystemProxyPacEngine::new())
        });
        reg.register(EngineMode::WinDivert, || {
            Arc::new(windivert_engine::WinDivertEngine::new())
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
        reg.register(EngineMode::WfpFirewall, || {
            Arc::new(wfp::WfpFirewallEngine::new())
        });
        reg.register(EngineMode::DirectNic, || {
            Arc::new(direct_nic::DirectNicEngine::new())
        });
        reg.register(EngineMode::WinsockHook, || {
            Arc::new(hook::WinsockHookEngine::new())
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

    /// Compatibility constructor. Missing and mismatched factories produce an
    /// inert descriptor that refuses activation, never a different data plane.
    pub fn create(&self, mode: EngineMode) -> Arc<dyn TrafficEngine> {
        self.try_create(mode).unwrap_or_else(|err| {
            Arc::new(reserved::Slot::new(mode, "引擎不可用", err.to_string()))
        })
    }

    /// Describe registered modes in stable order, including unavailable slots.
    pub fn descriptors(&self) -> Vec<EngineDescriptor> {
        self.order
            .iter()
            .map(|mode| {
                let engine = self.create(*mode);
                EngineDescriptor {
                    mode: engine.mode(),
                    name: engine.name(),
                    stage: engine.stage(),
                    capabilities: engine.capabilities(),
                }
            })
            .collect()
    }
}
