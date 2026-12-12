use crate::{EngineCapabilities, TrafficEngine, direct_nic, hook, mixed, tun, wfp, windivert_engine};
use proxyfiter_core::{EngineMode, ImplementationStage};
use std::collections::HashMap;
use std::sync::Arc;

pub type EngineFactory = Box<dyn Fn() -> Arc<dyn TrafficEngine> + Send + Sync>;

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
    pub fn empty() -> Self {
        Self {
            order: Vec::new(),
            factories: HashMap::new(),
        }
    }

    /// Registers all 8 built-in routing/interception engines in canonical display order.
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
        reg.register(EngineMode::WfpCalloutRedirect, || {
            Arc::new(wfp::WfpCalloutRedirectEngine::new())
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

    pub fn register<F>(&mut self, mode: EngineMode, factory: F)
    where
        F: Fn() -> Arc<dyn TrafficEngine> + Send + Sync + 'static,
    {
        if !self.order.contains(&mode) {
            self.order.push(mode);
        }
        self.factories.insert(mode, Box::new(factory));
    }

    pub fn create(&self, mode: EngineMode) -> Arc<dyn TrafficEngine> {
        if let Some(f) = self.factories.get(&mode) {
            f()
        } else {
            Arc::new(mixed::MixedInboundEngine::new())
        }
    }

    pub fn descriptors(&self) -> Vec<EngineDescriptor> {
        self.order
            .iter()
            .filter_map(|m| self.factories.get(m))
            .map(|factory| {
                let engine = factory();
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
