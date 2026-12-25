//! A candidate listener gets its own policy before it starts accepting connections.
//! Failed transitions cannot publish candidate settings to an existing listener.

use arc_swap::ArcSwap;
use proxyfilter_core::{
    AppConfig, DefaultRulePolicy, FlowQuery, MatchOutcome, ProxyGroup, ProxyNode, RuleEngine,
    Tables, TelemetryStore,
};
use proxyfilter_engine::{EngineContext, LoopGuard};
use std::collections::HashMap;
use std::sync::Arc;

/// Every routing table of a configuration, in the shape the rule engine compiles.
pub(super) fn tables(cfg: &AppConfig) -> Tables {
    Tables {
        rules: cfg.rules.clone(),
        proxies: cfg.proxies.clone(),
        groups: cfg.proxy_groups.clone(),
        chains: cfg.proxy_chains.clone(),
    }
}

/// Read-only desktop access to the rule engine currently serving new connections.
#[derive(Clone)]
pub struct LiveRules(pub(super) Arc<ArcSwap<EngineContext>>);

impl LiveRules {
    pub(super) fn new(
        cfg: &AppConfig,
        telemetry: Arc<TelemetryStore>,
        guard: Arc<LoopGuard>,
    ) -> Self {
        let policy = DefaultRulePolicy {
            enabled: cfg.default_rule_enabled,
            priority: cfg.default_rule_priority,
        };
        let rules = RuleEngine::new_with_chains(tables(cfg), cfg.default_action.clone(), policy);
        proxyfilter_engine::independent_nic::set_enabled(cfg.independent_nic_path);
        proxyfilter_engine::dns::set_global(&cfg.dns_and_leak.server);
        Self(Arc::new(ArcSwap::from_pointee(context(
            cfg, rules, telemetry, guard,
        ))))
    }

    pub(super) fn candidate(&self, cfg: &AppConfig) -> Arc<EngineContext> {
        let current = self.0.load();
        let rules = current.rules.fork();
        let policy = DefaultRulePolicy {
            enabled: cfg.default_rule_enabled,
            priority: cfg.default_rule_priority,
        };
        rules.hot_reload_with_chains(tables(cfg), cfg.default_action.clone(), policy);
        Arc::new(context(
            cfg,
            rules,
            Arc::clone(&current.telemetry),
            Arc::clone(&current.loop_guard),
        ))
    }

    /// Version of the currently published rule snapshot.
    pub fn version(&self) -> u64 {
        self.0.load().rules.version()
    }

    /// Evaluate a proposed flow without issuing a connection or increasing hit counters.
    pub fn preview(&self, query: &FlowQuery<'_>) -> MatchOutcome {
        self.0.load().rules.preview(query)
    }

    /// Counter snapshots are shared for rule IDs retained across listener changes.
    pub fn hit_snapshot(&self) -> HashMap<String, u64> {
        self.0.load().rules.hit_snapshot()
    }

    /// Live hit count for the built-in Default rule.
    #[cfg_attr(not(feature = "desktop"), allow(dead_code))]
    pub fn default_hit_count(&self) -> u64 {
        self.0.load().rules.default_hit_count()
    }

    /// Return a configured node and transient probe results for the current session.
    pub fn lookup_proxy(&self, id: &str) -> Option<ProxyNode> {
        self.0.load().rules.lookup_proxy(id)
    }

    /// Return a configured logical proxy group from the live snapshot.
    pub fn lookup_group(&self, id: &str) -> Option<ProxyGroup> {
        self.0.load().rules.snapshot().lookup_group(id)
    }
}

fn context(
    cfg: &AppConfig,
    rules: RuleEngine,
    telemetry: Arc<TelemetryStore>,
    loop_guard: Arc<LoopGuard>,
) -> EngineContext {
    EngineContext {
        rules: Arc::new(rules),
        telemetry,
        loop_guard,
        dns_cfg: Arc::new(ArcSwap::from_pointee(cfg.dns_and_leak.clone())),
        protection: Arc::new(ArcSwap::from_pointee(cfg.advanced_protection.clone())),
        mixed_listen_addr: cfg.mixed_listen_addr.clone(),
        tun_name: cfg.tun_name.clone(),
        tun_mtu: cfg.tun_mtu,
        tun_ipv6: cfg.tun_ipv6,
        port: None,
        stack: proxyfilter_engine::StackOptions {
            mixed_auth: cfg.mixed_auth.clone().map(Arc::new),
            companion: false,
            mixed_protocol: cfg.mixed_protocol,
            fallback_ports: cfg.main_port_fallbacks(),
        },
    }
}
