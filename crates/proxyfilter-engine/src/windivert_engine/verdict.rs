//! One rule decision per UDP flow, revalidated per flow on policy reloads.
//!
//! Every new UDP flow passes the decision thread, where the first datagrams of
//! a QUIC connection name the host. On policy reload (including in-place
//! `ctx.protection.store` / `ctx.dns_cfg.store` updates), unaffected flows keep
//! both their routing decision and their sniffed QUIC `host`.

use crate::tun::eim::{compute_udp_fingerprint, fingerprint_still_valid, UdpRouteFingerprint};
use crate::EngineContext;
use proxyfilter_core::{
    AdvancedProtectionConfig, CompiledRuleSnapshot, DnsAndLeakConfig, MatchOutcome,
    TransportProtocol,
};
use std::collections::{BTreeMap, HashMap};
use std::net::SocketAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

const MAX_FLOWS: usize = 16_384;

/// Source and destination of a UDP flow.
pub(super) type FlowId = (SocketAddr, SocketAddr);

/// Full policy generation stamp covering context replacement, rule reloads, and
/// in-place `ctx.protection.store` / `ctx.dns_cfg.store` updates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct PolicyStamp {
    pub(super) policy_epoch: u64,
    pub(super) ctx_ptr: usize,
    pub(super) rules_version: u64,
    pub(super) rules_ptr: usize,
    pub(super) protection_ptr: usize,
    pub(super) dns_ptr: usize,
}

/// Holds strong references alongside a [`PolicyStamp`] so allocator reuse can
/// never cause false pointer equality across policy reloads.
pub(super) struct PolicyToken {
    pub(super) stamp: PolicyStamp,
    _rules: Arc<CompiledRuleSnapshot>,
    _protection: Arc<AdvancedProtectionConfig>,
    _dns: Arc<DnsAndLeakConfig>,
}

impl PolicyToken {
    pub(super) fn capture(
        policy_epoch: &AtomicU64,
        ctx: &EngineContext,
    ) -> (
        Self,
        Arc<CompiledRuleSnapshot>,
        Arc<AdvancedProtectionConfig>,
        Arc<DnsAndLeakConfig>,
    ) {
        let rules = ctx.rules.snapshot();
        let protection = ctx.protection.load_full();
        let dns = ctx.dns_cfg.load_full();
        let stamp = PolicyStamp {
            policy_epoch: policy_epoch.load(Ordering::Acquire),
            ctx_ptr: ctx as *const EngineContext as usize,
            rules_version: rules.version,
            rules_ptr: Arc::as_ptr(&rules) as usize,
            protection_ptr: Arc::as_ptr(&protection) as usize,
            dns_ptr: Arc::as_ptr(&dns) as usize,
        };
        let token = Self {
            stamp,
            _rules: Arc::clone(&rules),
            _protection: Arc::clone(&protection),
            _dns: Arc::clone(&dns),
        };
        (token, rules, protection, dns)
    }

    pub(super) fn matches(&self, other: &PolicyStamp) -> bool {
        self.stamp == *other
    }
}

/// What was decided for a flow, and the host name it announced.
#[derive(Debug, Clone)]
pub(super) struct UdpDecision {
    pub outcome: MatchOutcome,
    /// Name read from the flow's first datagrams.
    pub host: Option<String>,
    /// The name decided, so the proxy is asked for the name instead of the
    /// address local DNS returned.
    pub named: bool,
    /// Whether the flow's first UDP datagram looked like a QUIC Long Header.
    pub is_quic: bool,
}

struct Verdict {
    pid: u32,
    process_name: String,
    process_path: String,
    decision: UdpDecision,
    fingerprint: Option<UdpRouteFingerprint>,
    used: Instant,
    seq: u64,
}

/// Decisions of the live UDP flows, revalidated individually when policy changes.
#[derive(Default)]
pub(super) struct UdpVerdicts {
    flows: HashMap<FlowId, Verdict>,
    /// Flows from least to most recently used, so a full table drops its
    /// oldest entry without looking at all of them.
    order: BTreeMap<u64, FlowId>,
    next_seq: u64,
    policy: Option<PolicyToken>,
}

impl UdpVerdicts {
    /// Revalidate existing entries when the full policy stamp changes.
    ///
    /// Returns `true` when a policy change occurred (callers should clear/refresh
    /// the packet-loop fast path so the next datagram of each flow is checked
    /// against the revalidated table). Unaffected flows keep both their routing
    /// decision and their sniffed QUIC `host`.
    pub(super) fn revalidate(
        &mut self,
        token: PolicyToken,
        ctx: &EngineContext,
        snapshot: &CompiledRuleSnapshot,
        protection: &AdvancedProtectionConfig,
        dns: &DnsAndLeakConfig,
        idle: Duration,
    ) -> bool {
        if self
            .policy
            .as_ref()
            .is_some_and(|cur| cur.matches(&token.stamp))
        {
            return false;
        }
        let mut evicted = Vec::new();
        for (&id, verdict) in &self.flows {
            if verdict.used.elapsed() > idle {
                evicted.push((id, verdict.seq));
                continue;
            }
            let Some(old_fp) = verdict.fingerprint.as_ref() else {
                evicted.push((id, verdict.seq));
                continue;
            };
            // Always evict previously blocked / unusable entries so relaxed
            // rules or policy updates take effect immediately.
            if old_fp.outbound_key.is_none() || old_fp.blocked_by_policy {
                evicted.push((id, verdict.seq));
                continue;
            }
            let new_fp = compute_udp_fingerprint(
                ctx,
                snapshot,
                protection,
                dns,
                (verdict.pid, &verdict.process_name, &verdict.process_path),
                None,
                verdict.decision.host.as_deref(),
                id.1,
                Some(verdict.decision.is_quic),
            );
            if !fingerprint_still_valid(old_fp, &new_fp, snapshot, TransportProtocol::Udp) {
                evicted.push((id, verdict.seq));
            }
        }
        for (id, seq) in evicted {
            self.order.remove(&seq);
            self.flows.remove(&id);
        }
        self.policy = Some(token);
        true
    }

    /// Whether a live decision already exists for `id` belonging to `pid` within `idle`.
    pub(super) fn knows_live(&self, id: &FlowId, pid: u32, idle: Duration) -> bool {
        self.flows
            .get(id)
            .is_some_and(|v| v.pid == pid && v.used.elapsed() <= idle)
    }

    /// The decision for a flow of the same app used within `idle`.
    pub(super) fn get(&mut self, id: &FlowId, pid: u32, idle: Duration) -> Option<UdpDecision> {
        let verdict = self.flows.get_mut(id)?;
        if verdict.pid != pid || verdict.used.elapsed() > idle {
            let seq = verdict.seq;
            self.order.remove(&seq);
            self.flows.remove(id);
            return None;
        }
        self.order.remove(&verdict.seq);
        self.next_seq += 1;
        verdict.seq = self.next_seq;
        verdict.used = Instant::now();
        self.order.insert(verdict.seq, *id);
        Some(verdict.decision.clone())
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn put(
        &mut self,
        id: FlowId,
        pid: u32,
        process_name: String,
        process_path: String,
        decision: UdpDecision,
        fingerprint: Option<UdpRouteFingerprint>,
        idle: Duration,
    ) {
        if let Some(prev) = self.flows.remove(&id) {
            self.order.remove(&prev.seq);
        }
        // Drop what has expired at the old end, then make room if still full.
        while let Some((&seq, &oldest)) = self.order.first_key_value() {
            let expired = self
                .flows
                .get(&oldest)
                .is_none_or(|v| v.used.elapsed() > idle);
            if !expired && self.flows.len() < MAX_FLOWS {
                break;
            }
            self.order.remove(&seq);
            self.flows.remove(&oldest);
        }
        self.next_seq += 1;
        let seq = self.next_seq;
        self.order.insert(seq, id);
        let used = Instant::now();
        self.flows.insert(
            id,
            Verdict {
                pid,
                process_name,
                process_path,
                decision,
                fingerprint,
                used,
                seq,
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tun::eim::{fingerprint_from_outcome, proxy_endpoint_signature, UdpOutboundKey};
    use proxyfilter_core::{
        ProxyGroup, ProxyGroupStrategy, ProxyNode, ProxyProtocol, RoutingRule, RuleAction,
        RuleSource, UdpPolicy,
    };

    fn test_node(id: &str, host: &str, port: u16, healthy: bool) -> ProxyNode {
        ProxyNode {
            ipsec_psk: None,
            id: id.into(),
            name: id.into(),
            protocol: ProxyProtocol::Socks5,
            host: host.into(),
            port,
            username: None,
            password: None,
            cipher: None,
            tls_skip_verify: false,
            tls_fragment: false,
            supports_udp: true,
            bind_nic_id: None,
            dns: Vec::new(),
            tags: Vec::new(),
            latency_ms: Some(30),
            healthy,
        }
    }

    fn outcome(id: &str, action: RuleAction) -> UdpDecision {
        let outcome = MatchOutcome {
            rule_id: id.into(),
            rule_name: id.into(),
            rule_source: RuleSource::User,
            action,
            via_nic: None,
            nic_missing_policy: Default::default(),
            eval_ns: 0,
        };
        UdpDecision {
            outcome,
            host: Some(format!("{id}.example")),
            named: true,
            is_quic: false,
        }
    }

    #[test]
    fn a_flow_keeps_its_decision_until_the_app_policy_or_idle_time_changes() {
        let id = (
            "10.0.0.2:5000".parse().unwrap(),
            "1.1.1.1:443".parse().unwrap(),
        );
        let idle = Duration::from_secs(60);
        let mut seen = UdpVerdicts::default();
        assert!(seen.get(&id, 7, idle).is_none());
        seen.put(
            id,
            7,
            "app.exe".into(),
            String::new(),
            outcome("by-name", RuleAction::Proxy("n".into())),
            None,
            idle,
        );
        let kept = seen.get(&id, 7, idle).unwrap();
        assert_eq!(kept.outcome.rule_id, "by-name");
        assert_eq!(kept.host.as_deref(), Some("by-name.example"));
        assert!(
            seen.get(&id, 8, idle).is_none(),
            "another app took the port"
        );

        seen.put(
            id,
            7,
            "app.exe".into(),
            String::new(),
            outcome("a", RuleAction::Proxy("n".into())),
            None,
            idle,
        );
        std::thread::sleep(Duration::from_millis(5));
        assert!(!seen.knows_live(&id, 7, Duration::from_millis(1)));
        assert!(seen.get(&id, 7, Duration::from_millis(1)).is_none());

        seen.put(
            id,
            7,
            "app.exe".into(),
            String::new(),
            outcome("live", RuleAction::Proxy("n".into())),
            None,
            idle,
        );
        assert!(seen.knows_live(&id, 7, idle));
        assert!(
            !seen.knows_live(&id, 8, idle),
            "another PID reusing the port must not skip QUIC SNI waiting"
        );
    }

    #[test]
    fn unrelated_reload_preserves_quic_host_and_inplace_protection_store_evicts() {
        let ctx = crate::transparent::tests::ctx(RuleAction::Direct);
        let node = test_node("n1", "198.51.100.1", 1080, true);
        let rule_quic = RoutingRule {
            id: "r-quic".into(),
            name: "quic".into(),
            enabled: true,
            domains: vec!["video.example".into()],
            action: RuleAction::Proxy("n1".into()),
            ..Default::default()
        };
        ctx.rules.hot_reload_with_policy(
            vec![rule_quic.clone()],
            vec![node.clone()],
            Vec::new(),
            RuleAction::Direct,
            Default::default(),
        );
        let epoch = AtomicU64::new(1);
        let idle = Duration::from_secs(60);
        let id = (
            "10.0.0.2:55000".parse().unwrap(),
            "203.0.113.9:443".parse().unwrap(),
        );

        let mut seen = UdpVerdicts::default();
        let (tok1, snap1, prot1, dns1) = PolicyToken::capture(&epoch, &ctx);
        seen.revalidate(tok1, &ctx, &snap1, &prot1, &dns1, idle);
        let mut exact_decision = outcome("r-quic", RuleAction::Proxy("n1".into()));
        exact_decision.host = Some("video.example".into());
        exact_decision.is_quic = true;
        let fp = fingerprint_from_outcome(
            &snap1,
            &prot1,
            &dns1,
            &exact_decision.outcome,
            true,
            None,
            exact_decision.host.as_deref(),
            id.1,
            false,
            false,
            Some(true),
        );
        seen.put(
            id,
            7,
            "browser.exe".into(),
            String::new(),
            exact_decision,
            Some(fp),
            idle,
        );

        // Reload with an unrelated rule: QUIC flow + sniffed host must survive!
        let unrelated = RoutingRule {
            id: "r-other".into(),
            name: "other".into(),
            enabled: true,
            domains: vec!["other.example".into()],
            action: RuleAction::Block,
            ..Default::default()
        };
        ctx.rules.hot_reload_with_policy(
            vec![unrelated.clone(), rule_quic.clone()],
            vec![node.clone()],
            Vec::new(),
            RuleAction::Direct,
            Default::default(),
        );
        let (tok2, snap2, prot2, dns2) = PolicyToken::capture(&epoch, &ctx);
        assert!(seen.revalidate(tok2, &ctx, &snap2, &prot2, &dns2, idle));
        let kept = seen
            .get(&id, 7, idle)
            .expect("unrelated reload must keep QUIC flow");
        assert_eq!(kept.host.as_deref(), Some("video.example"));
        assert!(kept.named);

        // Same policy stamp does not re-trigger revalidation.
        let (tok2_dup, snap2_dup, prot2_dup, dns2_dup) = PolicyToken::capture(&epoch, &ctx);
        assert!(!seen.revalidate(tok2_dup, &ctx, &snap2_dup, &prot2_dup, &dns2_dup, idle));

        // In-place `ctx.protection.store(...)` without touching `policy_epoch`
        // or `rules.version` MUST detect the change and evict the affected flow.
        let mut prot_block = (*ctx.protection.load_full()).clone();
        prot_block.udp_policy = UdpPolicy::BlockAllUdpOnRuleMatch;
        ctx.protection.store(Arc::new(prot_block));
        let (tok3, snap3, prot3, dns3) = PolicyToken::capture(&epoch, &ctx);
        assert!(seen.revalidate(tok3, &ctx, &snap3, &prot3, &dns3, idle));
        assert!(
            seen.get(&id, 7, idle).is_none(),
            "in-place ctx.protection.store must evict blocked UDP verdict"
        );
    }

    #[test]
    fn load_balance_verdict_stays_alive_until_bound_node_fails() {
        let ctx = crate::transparent::tests::ctx(RuleAction::Direct);
        let n1 = test_node("n1", "198.51.100.1", 1080, true);
        let n2 = test_node("n2", "198.51.100.2", 1080, true);
        let grp = ProxyGroup {
            id: "lb".into(),
            name: "LB".into(),
            strategy: ProxyGroupStrategy::LoadBalance,
            members: vec!["n1".into(), "n2".into()],
            ..Default::default()
        };
        let rule = RoutingRule {
            id: "r-game".into(),
            name: "game".into(),
            enabled: true,
            action: RuleAction::Proxy("lb".into()),
            ..Default::default()
        };
        ctx.rules.hot_reload_with_policy(
            vec![rule.clone()],
            vec![n1.clone(), n2.clone()],
            vec![grp.clone()],
            RuleAction::Direct,
            Default::default(),
        );
        let epoch = AtomicU64::new(1);
        let idle = Duration::from_secs(60);
        let id = (
            "10.0.0.2:19132".parse().unwrap(),
            "203.0.113.10:19132".parse().unwrap(),
        );
        let (tok1, snap1, prot1, dns1) = PolicyToken::capture(&epoch, &ctx);
        let mut seen = UdpVerdicts::default();
        seen.revalidate(tok1, &ctx, &snap1, &prot1, &dns1, idle);
        let mut fp = compute_udp_fingerprint(
            &ctx,
            &snap1,
            &prot1,
            &dns1,
            (7, "mc.exe", ""),
            None,
            None,
            id.1,
            Some(false),
        );
        fp.action = RuleAction::Proxy("n2".into());
        fp.outbound_key = Some(UdpOutboundKey::Proxy {
            node_id: "n2".into(),
            via_nic: None,
            endpoint_sig: proxy_endpoint_signature(&n2),
        });
        seen.put(
            id,
            7,
            "mc.exe".into(),
            String::new(),
            outcome("r-game", RuleAction::Proxy("n2".into())),
            Some(fp),
            idle,
        );

        // Reload snapshot with unchanged healthy members -> preserved.
        ctx.rules.hot_reload_with_policy(
            vec![rule.clone()],
            vec![n1.clone(), n2],
            vec![grp.clone()],
            RuleAction::Direct,
            Default::default(),
        );
        let (tok2, snap2, prot2, dns2) = PolicyToken::capture(&epoch, &ctx);
        assert!(seen.revalidate(tok2, &ctx, &snap2, &prot2, &dns2, idle));
        assert!(seen.get(&id, 7, idle).is_some());

        // Bound member n2 becomes unhealthy -> evicted.
        ctx.rules.hot_reload_with_policy(
            vec![rule],
            vec![n1, test_node("n2", "198.51.100.2", 1080, false)],
            vec![grp],
            RuleAction::Direct,
            Default::default(),
        );
        let (tok3, snap3, prot3, dns3) = PolicyToken::capture(&epoch, &ctx);
        assert!(seen.revalidate(tok3, &ctx, &snap3, &prot3, &dns3, idle));
        assert!(seen.get(&id, 7, idle).is_none());
    }

    #[test]
    fn the_table_stays_bounded_and_drops_the_least_recently_used() {
        let mut seen = UdpVerdicts::default();
        let dst: SocketAddr = "1.1.1.1:443".parse().unwrap();
        let idle = Duration::from_secs(60);
        let flow = |n: u32| (SocketAddr::new(std::net::Ipv4Addr::from(n).into(), 1), dst);
        for n in 0..MAX_FLOWS as u32 {
            seen.put(
                flow(n),
                1,
                "app.exe".into(),
                String::new(),
                outcome("a", RuleAction::Proxy("n".into())),
                None,
                idle,
            );
        }
        // Using the first flow leaves the second as the oldest.
        assert!(seen.get(&flow(0), 1, idle).is_some());
        for n in MAX_FLOWS as u32..MAX_FLOWS as u32 + 10 {
            seen.put(
                flow(n),
                1,
                "app.exe".into(),
                String::new(),
                outcome("a", RuleAction::Proxy("n".into())),
                None,
                idle,
            );
        }
        assert_eq!(seen.flows.len(), MAX_FLOWS);
        assert_eq!(seen.order.len(), MAX_FLOWS);
        assert!(seen.knows_live(&flow(0), 1, idle));
        assert!(!seen.knows_live(&flow(1), 1, idle));
    }
}
