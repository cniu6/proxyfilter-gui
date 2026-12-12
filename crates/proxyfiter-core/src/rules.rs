use crate::model::{EngineMode, ProxyNode, ProxyProtocol, RoutingRule, RuleAction, TransportProtocol};
use arc_swap::ArcSwap;
use ipnet::IpNet;
use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Instant;

#[derive(Debug, Clone)]
pub struct FlowQuery<'a> {
    pub process_name: &'a str,
    pub process_path: &'a str,
    pub dst_domain: Option<&'a str>,
    pub dst_ip: Option<IpAddr>,
    pub dst_port: u16,
    pub protocol: TransportProtocol,
}

#[derive(Debug, Clone)]
pub struct MatchOutcome {
    pub rule_id: String,
    pub rule_name: String,
    pub action: RuleAction,
    pub preferred_engine: Option<EngineMode>,
    pub eval_ns: u64,
}

#[derive(Debug, Clone)]
struct PortRange {
    start: u16,
    end: u16,
}

impl PortRange {
    fn parse(spec: &str) -> Option<Self> {
        let trimmed = spec.trim();
        if let Some((a, b)) = trimmed.split_once('-') {
            let start = a.trim().parse::<u16>().ok()?;
            let end = b.trim().parse::<u16>().ok()?;
            Some(Self {
                start: start.min(end),
                end: start.max(end),
            })
        } else {
            let p = trimmed.parse::<u16>().ok()?;
            Some(Self { start: p, end: p })
        }
    }

    #[inline]
    fn contains(&self, port: u16) -> bool {
        port >= self.start && port <= self.end
    }
}

#[derive(Debug, Clone)]
enum DomainMatcher {
    Exact(String),
    Suffix(String),
    Keyword(String),
}

impl DomainMatcher {
    fn parse(pattern: &str) -> Self {
        let lower = pattern.trim().to_ascii_lowercase();
        if let Some(suffix) = lower.strip_prefix('.') {
            Self::Suffix(suffix.to_string())
        } else if let Some(inner) = lower.strip_prefix('*').and_then(|s| s.strip_suffix('*')) {
            Self::Keyword(inner.to_string())
        } else if let Some(suffix) = lower.strip_prefix("*.") {
            Self::Suffix(suffix.to_string())
        } else {
            Self::Exact(lower)
        }
    }

    #[inline]
    fn matches(&self, domain_lower: &str) -> bool {
        match self {
            Self::Exact(d) => domain_lower == d,
            Self::Suffix(s) => {
                domain_lower == s
                    || (domain_lower.len() > s.len()
                        && domain_lower.ends_with(s)
                        && domain_lower.as_bytes()[domain_lower.len() - s.len() - 1] == b'.')
            }
            Self::Keyword(k) => domain_lower.contains(k),
        }
    }
}

#[derive(Debug)]
struct CompiledRule {
    raw: RoutingRule,
    process_exact: Vec<String>,
    process_prefixes: Vec<String>,
    domains: Vec<DomainMatcher>,
    cidrs: Vec<IpNet>,
    ports: Vec<PortRange>,
    hits: AtomicU64,
}

impl CompiledRule {
    fn compile(raw: RoutingRule) -> Self {
        let mut process_exact = Vec::new();
        let mut process_prefixes = Vec::new();
        for p in &raw.processes {
            let lower = p.trim().to_ascii_lowercase();
            if let Some(prefix) = lower.strip_suffix('*') {
                process_prefixes.push(prefix.to_string());
            } else if !lower.is_empty() {
                process_exact.push(lower);
            }
        }
        let domains = raw.domains.iter().map(|d| DomainMatcher::parse(d)).collect();
        let cidrs = raw
            .cidrs
            .iter()
            .filter_map(|c| c.trim().parse::<IpNet>().ok())
            .collect();
        let ports = raw.ports.iter().filter_map(|p| PortRange::parse(p)).collect();

        Self {
            hits: AtomicU64::new(raw.hit_count),
            raw,
            process_exact,
            process_prefixes,
            domains,
            cidrs,
            ports,
        }
    }

    #[inline]
    fn matches(&self, query: &FlowQuery<'_>, proc_lower: &str, domain_lower: Option<&str>) -> bool {
        if !self.raw.enabled {
            return false;
        }
        if self.raw.protocol != TransportProtocol::Any && self.raw.protocol != query.protocol {
            return false;
        }
        if !self.process_exact.is_empty() || !self.process_prefixes.is_empty() {
            let proc_ok = self.process_exact.iter().any(|p| p == proc_lower)
                || self.process_prefixes.iter().any(|p| proc_lower.starts_with(p));
            if !proc_ok {
                return false;
            }
        }
        if !self.ports.is_empty() && !self.ports.iter().any(|r| r.contains(query.dst_port)) {
            return false;
        }
        if !self.domains.is_empty() {
            let Some(dom) = domain_lower else {
                return false;
            };
            if !self.domains.iter().any(|m| m.matches(dom)) {
                return false;
            }
        }
        if !self.cidrs.is_empty() {
            let Some(ip) = query.dst_ip else {
                return false;
            };
            if !self.cidrs.iter().any(|net| net.contains(&ip)) {
                return false;
            }
        }
        true
    }
}

#[derive(Debug)]
pub struct CompiledRuleSnapshot {
    pub version: u64,
    rules: Vec<CompiledRule>,
    /// O(1) index from lowercase process name to candidate rule indices (sorted by priority)
    process_index: HashMap<String, Vec<usize>>,
    /// Indices of rules that apply regardless of process name (wildcard / domain / CIDR rules)
    global_indices: Vec<usize>,
    /// Proxy health & latency cache for adaptive routing
    proxies: HashMap<String, ProxyNode>,
    default_action: RuleAction,
}

impl CompiledRuleSnapshot {
    pub fn compile(
        version: u64,
        mut rules: Vec<RoutingRule>,
        proxies: Vec<ProxyNode>,
        default_action: RuleAction,
    ) -> Self {
        rules.sort_by(|a, b| b.priority.cmp(&a.priority));
        let compiled: Vec<CompiledRule> = rules.into_iter().map(CompiledRule::compile).collect();

        let mut process_index: HashMap<String, Vec<usize>> = HashMap::new();
        let mut global_indices = Vec::new();

        for (idx, r) in compiled.iter().enumerate() {
            if r.process_exact.is_empty() && r.process_prefixes.is_empty() {
                global_indices.push(idx);
            } else {
                for p in &r.process_exact {
                    process_index.entry(p.clone()).or_default().push(idx);
                }
                if !r.process_prefixes.is_empty() {
                    global_indices.push(idx);
                }
            }
        }

        let proxy_map = proxies.into_iter().map(|p| (p.id.clone(), p)).collect();

        Self {
            version,
            rules: compiled,
            process_index,
            global_indices,
            proxies: proxy_map,
            default_action,
        }
    }

    pub fn evaluate(&self, query: &FlowQuery<'_>) -> MatchOutcome {
        let start = Instant::now();
        let proc_lower = query.process_name.to_ascii_lowercase();
        let dom_lower = query.dst_domain.map(|d| d.to_ascii_lowercase());

        // Fast path: check process-indexed rules merged with global rules in priority order
        let mut best_idx: Option<usize> = None;

        if let Some(candidates) = self.process_index.get(&proc_lower) {
            for &idx in candidates {
                if self.rules[idx].matches(query, &proc_lower, dom_lower.as_deref()) {
                    best_idx = Some(idx);
                    break;
                }
            }
        }

        for &idx in &self.global_indices {
            if let Some(prev) = best_idx {
                if idx >= prev {
                    break;
                }
            }
            if self.rules[idx].matches(query, &proc_lower, dom_lower.as_deref()) {
                best_idx = Some(idx);
                break;
            }
        }

        if let Some(idx) = best_idx {
            let rule = &self.rules[idx];
            rule.hits.fetch_add(1, Ordering::Relaxed);
            let resolved_action = self.resolve_adaptive(&rule.raw.action, query.protocol);
            return MatchOutcome {
                rule_id: rule.raw.id.clone(),
                rule_name: rule.raw.name.clone(),
                action: resolved_action,
                preferred_engine: rule.raw.preferred_engine,
                eval_ns: start.elapsed().as_nanos() as u64,
            };
        }

        MatchOutcome {
            rule_id: "default".to_string(),
            rule_name: "默认兜底策略".to_string(),
            action: self.default_action.clone(),
            preferred_engine: None,
            eval_ns: start.elapsed().as_nanos() as u64,
        }
    }

    /// Adaptive rule resolution: picks the lowest-latency healthy proxy supporting the protocol (e.g. UDP)
    fn resolve_adaptive(&self, action: &RuleAction, proto: TransportProtocol) -> RuleAction {
        let RuleAction::AdaptiveGroup {
            candidates,
            fallback_direct,
            max_latency_ms,
        } = action
        else {
            return action.clone();
        };

        let needs_udp = matches!(proto, TransportProtocol::Udp | TransportProtocol::Quic);
        let best = candidates
            .iter()
            .filter_map(|id| self.proxies.get(id))
            .filter(|node| node.healthy && (!needs_udp || node.supports_udp))
            .filter(|node| node.latency_ms.unwrap_or(0) <= *max_latency_ms)
            .min_by_key(|node| node.latency_ms.unwrap_or(u32::MAX));

        if let Some(node) = best {
            RuleAction::Proxy(node.id.clone())
        } else if *fallback_direct {
            RuleAction::Direct
        } else {
            RuleAction::Block
        }
    }

    pub fn hit_snapshot(&self) -> HashMap<String, u64> {
        self.rules
            .iter()
            .map(|r| (r.raw.id.clone(), r.hits.load(Ordering::Relaxed)))
            .collect()
    }
}

/// Lock-free hot-swappable rule engine (< 0.1s reload target, nanosecond lookup)
pub struct RuleEngine {
    snapshot: ArcSwap<CompiledRuleSnapshot>,
    version: AtomicU64,
}

impl RuleEngine {
    pub fn new(
        rules: Vec<RoutingRule>,
        proxies: Vec<ProxyNode>,
        default_action: RuleAction,
    ) -> Self {
        let snap = CompiledRuleSnapshot::compile(1, rules, proxies, default_action);
        Self {
            snapshot: ArcSwap::from_pointee(snap),
            version: AtomicU64::new(1),
        }
    }

    #[inline]
    pub fn evaluate(&self, query: &FlowQuery<'_>) -> MatchOutcome {
        self.snapshot.load().evaluate(query)
    }

    pub fn hot_reload(
        &self,
        rules: Vec<RoutingRule>,
        proxies: Vec<ProxyNode>,
        default_action: RuleAction,
    ) -> u64 {
        let ver = self.version.fetch_add(1, Ordering::SeqCst) + 1;
        let next = Arc::new(CompiledRuleSnapshot::compile(
            ver,
            rules,
            proxies,
            default_action,
        ));
        self.snapshot.store(next);
        ver
    }

    pub fn version(&self) -> u64 {
        self.version.load(Ordering::Relaxed)
    }

    pub fn hit_snapshot(&self) -> HashMap<String, u64> {
        self.snapshot.load().hit_snapshot()
    }

    pub fn lookup_proxy(&self, id: &str) -> Option<ProxyNode> {
        self.snapshot.load().proxies.get(id).cloned()
    }
}

pub fn default_sample_proxies() -> Vec<ProxyNode> {
    vec![
        ProxyNode {
            id: "hk-socks5".to_string(),
            name: "HK-Edge-01 (SOCKS5)".to_string(),
            protocol: ProxyProtocol::Socks5,
            host: "127.0.0.1".to_string(),
            port: 10808,
            username: None,
            password: None,
            supports_udp: true,
            bind_nic_id: None,
            latency_ms: Some(28),
            healthy: true,
            tx_bytes: 1_248_000_000,
            rx_bytes: 8_940_000_000,
        },
        ProxyNode {
            id: "jp-https".to_string(),
            name: "JP-Tokyo-02 (HTTPS)".to_string(),
            protocol: ProxyProtocol::Https,
            host: "127.0.0.1".to_string(),
            port: 10809,
            username: None,
            password: None,
            supports_udp: false,
            bind_nic_id: None,
            latency_ms: Some(49),
            healthy: true,
            tx_bytes: 420_000_000,
            rx_bytes: 2_310_000_000,
        },
        ProxyNode {
            id: "us-ss".to_string(),
            name: "US-West-03 (Shadowsocks)".to_string(),
            protocol: ProxyProtocol::Shadowsocks,
            host: "127.0.0.1".to_string(),
            port: 10810,
            username: None,
            password: None,
            supports_udp: true,
            bind_nic_id: None,
            latency_ms: Some(132),
            healthy: true,
            tx_bytes: 195_000_000,
            rx_bytes: 1_120_000_000,
        },
    ]
}

pub fn default_sample_rules() -> Vec<RoutingRule> {
    vec![
        RoutingRule {
            id: "rule-lan-bypass".to_string(),
            name: "内网/回环地址自动直连".to_string(),
            enabled: true,
            priority: 1000,
            processes: vec![],
            domains: vec![".local".to_string(), "localhost".to_string()],
            cidrs: vec![
                "127.0.0.0/8".to_string(),
                "10.0.0.0/8".to_string(),
                "172.16.0.0/12".to_string(),
                "192.168.0.0/16".to_string(),
            ],
            ports: vec![],
            protocol: TransportProtocol::Any,
            preferred_engine: Some(EngineMode::DirectNic),
            action: RuleAction::Direct,
            anti_cheat_safe: true,
            hit_count: 14_820,
        },
        RoutingRule {
            id: "rule-dev-cli".to_string(),
            name: "开发工具链智能代理 (Cargo/Git/Cursor)".to_string(),
            enabled: true,
            priority: 850,
            processes: vec![
                "cargo.exe".to_string(),
                "git.exe".to_string(),
                "git-remote-https.exe".to_string(),
                "node.exe".to_string(),
            ],
            domains: vec![
                ".github.com".to_string(),
                ".crates.io".to_string(),
                ".rust-lang.org".to_string(),
            ],
            cidrs: vec![],
            ports: vec!["443".to_string(), "22".to_string()],
            protocol: TransportProtocol::Tcp,
            preferred_engine: Some(EngineMode::WinDivert),
            action: RuleAction::AdaptiveGroup {
                candidates: vec!["hk-socks5".to_string(), "jp-https".to_string()],
                fallback_direct: true,
                max_latency_ms: 150,
            },
            anti_cheat_safe: true,
            hit_count: 3_412,
        },
        RoutingRule {
            id: "rule-browser-quic".to_string(),
            name: "浏览器 TCP+UDP/QUIC 全协议分流".to_string(),
            enabled: true,
            priority: 750,
            processes: vec!["chrome.exe".to_string(), "msedge.exe".to_string()],
            domains: vec![".google.com".to_string(), ".youtube.com".to_string()],
            cidrs: vec![],
            ports: vec!["80".to_string(), "443".to_string()],
            protocol: TransportProtocol::Any,
            preferred_engine: Some(EngineMode::Tun),
            action: RuleAction::Proxy("hk-socks5".to_string()),
            anti_cheat_safe: true,
            hit_count: 8_930,
        },
        RoutingRule {
            id: "rule-game-nic".to_string(),
            name: "竞技游戏指定千兆有线网卡直连 (防反作弊/不断链)".to_string(),
            enabled: true,
            priority: 950,
            processes: vec!["valorant*.exe".to_string(), "cs2.exe".to_string()],
            domains: vec![],
            cidrs: vec![],
            ports: vec![],
            protocol: TransportProtocol::Any,
            preferred_engine: Some(EngineMode::DirectNic),
            action: RuleAction::DirectNic("nic-eth0".to_string()),
            anti_cheat_safe: true,
            hit_count: 2_190,
        },
        RoutingRule {
            id: "rule-telemetry-block".to_string(),
            name: "WFP 阻断异常遥测上报".to_string(),
            enabled: false,
            priority: 600,
            processes: vec![],
            domains: vec!["*telemetry*".to_string()],
            cidrs: vec![],
            ports: vec![],
            protocol: TransportProtocol::Any,
            preferred_engine: Some(EngineMode::WfpFirewall),
            action: RuleAction::Block,
            anti_cheat_safe: true,
            hit_count: 0,
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_rule_eval_speed_and_priority() {
        let engine = RuleEngine::new(
            default_sample_rules(),
            default_sample_proxies(),
            RuleAction::Direct,
        );
        let q = FlowQuery {
            process_name: "cargo.exe",
            process_path: "C:\\Users\\dev\\.cargo\\bin\\cargo.exe",
            dst_domain: Some("index.crates.io"),
            dst_ip: Some("104.16.1.1".parse().unwrap()),
            dst_port: 443,
            protocol: TransportProtocol::Tcp,
        };
        let out = engine.evaluate(&q);
        assert_eq!(out.rule_id, "rule-dev-cli");
        assert!(matches!(out.action, RuleAction::Proxy(ref id) if id == "hk-socks5"));
        assert!(out.eval_ns < 5_000_000); // far under 0.1s (5ms upper bound even in debug)
    }
}
