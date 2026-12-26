//! Rule previews run here with the same engine the server routes with; hit
//! counts are the server's.

use parking_lot::RwLock;
use proxyfilter_core::{AppConfig, DefaultRulePolicy, FlowQuery, MatchOutcome, RuleEngine, Tables};
use std::collections::HashMap;

pub struct LiveRules {
    engine: RuleEngine,
    pub(super) hits: RwLock<(HashMap<String, u64>, u64)>,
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

impl LiveRules {
    pub(super) fn new(config: &AppConfig) -> Self {
        Self {
            engine: RuleEngine::new_with_chains(
                tables(config),
                config.default_action.clone(),
                policy(config),
            ),
            hits: Default::default(),
        }
    }

    pub(super) fn publish(&self, config: &AppConfig) {
        self.engine.hot_reload_with_chains(
            tables(config),
            config.default_action.clone(),
            policy(config),
        );
    }

    pub fn version(&self) -> u64 {
        self.engine.version()
    }

    pub fn preview(&self, query: &FlowQuery<'_>) -> MatchOutcome {
        self.engine.preview(query)
    }

    pub fn hit_snapshot(&self) -> HashMap<String, u64> {
        self.hits.read().0.clone()
    }

    pub fn default_hit_count(&self) -> u64 {
        self.hits.read().1
    }
}
