//! Unified live rule preview engine and hit counters backed by either local
//! `UnifiedCore` or mirrored Host snapshots.
use parking_lot::RwLock;
use proxyfilter_core::{AppConfig, DefaultRulePolicy, FlowQuery, MatchOutcome, RuleEngine, Tables};
use std::collections::HashMap;
use std::sync::Arc;

#[derive(Clone)]
#[cfg_attr(
    any(windows, target_os = "linux", target_os = "macos"),
    allow(dead_code)
)]
pub(crate) enum UiRules {
    Local(crate::core::policy::LiveRules),
    Remote {
        engine: Arc<RuleEngine>,
        hits: Arc<RwLock<(HashMap<String, u64>, u64)>>,
    },
}

fn tables(config: &AppConfig) -> Tables {
    Tables {
        rules: config.rules.clone(),
        proxies: config.proxies.clone(),
        groups: config.proxy_groups.clone(),
        chains: config.proxy_chains.clone(),
    }
}

fn policy(config: &AppConfig) -> DefaultRulePolicy {
    DefaultRulePolicy {
        enabled: config.default_rule_enabled,
        priority: config.default_rule_priority,
    }
}

impl UiRules {
    pub(crate) fn remote(config: &AppConfig) -> Self {
        Self::Remote {
            engine: Arc::new(RuleEngine::new_with_chains(
                tables(config),
                config.default_action.clone(),
                policy(config),
            )),
            hits: Arc::new(RwLock::new((HashMap::new(), 0))),
        }
    }

    pub(crate) fn publish_remote(&self, config: &AppConfig) {
        if let Self::Remote { engine, .. } = self {
            engine.hot_reload_with_chains(
                tables(config),
                config.default_action.clone(),
                policy(config),
            );
        }
    }

    pub(crate) fn set_remote_hits(&self, map: HashMap<String, u64>, default_hits: u64) {
        if let Self::Remote { hits, .. } = self {
            *hits.write() = (map, default_hits);
        }
    }

    #[allow(dead_code)]
    pub(crate) fn version(&self) -> u64 {
        match self {
            Self::Local(live) => live.version(),
            Self::Remote { engine, .. } => engine.version(),
        }
    }

    pub(crate) fn preview(&self, query: &FlowQuery<'_>) -> MatchOutcome {
        match self {
            Self::Local(live) => live.preview(query),
            Self::Remote { engine, .. } => engine.preview(query),
        }
    }

    pub(crate) fn hit_snapshot(&self) -> HashMap<String, u64> {
        match self {
            Self::Local(live) => live.hit_snapshot(),
            Self::Remote { hits, .. } => hits.read().0.clone(),
        }
    }

    pub(crate) fn default_hit_count(&self) -> u64 {
        match self {
            Self::Local(live) => live.default_hit_count(),
            Self::Remote { hits, .. } => hits.read().1,
        }
    }
}
