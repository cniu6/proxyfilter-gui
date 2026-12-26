//! One rule decision per UDP flow.
//!
//! Every datagram passes the decision thread, but only the first ones of a
//! QUIC connection name the host. Without a memory the later ones would be
//! judged by address alone, leave by another route and count another hit.

use proxyfilter_core::MatchOutcome;
use std::collections::{BTreeMap, HashMap};
use std::net::SocketAddr;
use std::time::{Duration, Instant};

const MAX_FLOWS: usize = 16_384;

/// Source and destination of a UDP flow.
pub(super) type FlowId = (SocketAddr, SocketAddr);

/// What was decided for a flow, and the host name it announced.
#[derive(Debug, Clone)]
pub(super) struct UdpDecision {
    pub outcome: MatchOutcome,
    /// Name read from the flow's first datagrams.
    pub host: Option<String>,
    /// The name decided, so the proxy is asked for the name instead of the
    /// address local DNS returned.
    pub named: bool,
}

struct Verdict {
    pid: u32,
    decision: UdpDecision,
    used: Instant,
    seq: u64,
}

/// Decisions of the live UDP flows under one policy version.
#[derive(Default)]
pub(super) struct UdpVerdicts {
    flows: HashMap<FlowId, Verdict>,
    /// Live flows ordered from least-recently-used to most-recently-used.
    order: BTreeMap<u64, FlowId>,
    next_seq: u64,
    policy: Option<(u64, u64)>,
}

impl UdpVerdicts {
    /// Forget everything once the context or the rules have changed.
    pub(super) fn follow(&mut self, policy: (u64, u64)) {
        if self.policy != Some(policy) {
            self.flows.clear();
            self.order.clear();
            self.policy = Some(policy);
        }
    }

    /// Whether a live, unexpired verdict already exists for this flow and PID.
    pub(super) fn knows(&self, id: &FlowId, pid: u32, idle: Duration) -> bool {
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
        self.next_seq = self.next_seq.wrapping_add(1);
        verdict.seq = self.next_seq;
        verdict.used = Instant::now();
        self.order.insert(verdict.seq, *id);
        Some(verdict.decision.clone())
    }

    pub(super) fn put(&mut self, id: FlowId, pid: u32, decision: UdpDecision, idle: Duration) {
        if let Some(prev) = self.flows.remove(&id) {
            self.order.remove(&prev.seq);
        }
        // Evict expired flows from the oldest end in amortized O(log N).
        while let Some((&seq, &oldest_id)) = self.order.first_key_value() {
            let expired = self
                .flows
                .get(&oldest_id)
                .is_none_or(|v| v.used.elapsed() > idle);
            if !expired {
                break;
            }
            self.order.remove(&seq);
            self.flows.remove(&oldest_id);
        }
        while self.flows.len() >= MAX_FLOWS {
            let Some((_, oldest_id)) = self.order.pop_first() else {
                break;
            };
            self.flows.remove(&oldest_id);
        }
        self.next_seq = self.next_seq.wrapping_add(1);
        let seq = self.next_seq;
        let used = Instant::now();
        self.order.insert(seq, id);
        self.flows.insert(
            id,
            Verdict {
                pid,
                decision,
                used,
                seq,
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proxyfilter_core::{RuleAction, RuleSource};

    fn outcome(id: &str) -> UdpDecision {
        let outcome = MatchOutcome {
            rule_id: id.into(),
            rule_name: id.into(),
            rule_source: RuleSource::User,
            action: RuleAction::Proxy("n".into()),
            via_nic: None,
            nic_missing_policy: Default::default(),
            eval_ns: 0,
        };
        UdpDecision {
            outcome,
            host: Some(format!("{id}.example")),
            named: true,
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
        seen.follow((1, 1));
        assert!(seen.get(&id, 7, idle).is_none());
        seen.put(id, 7, outcome("by-name"), idle);
        seen.follow((1, 1));
        assert!(seen.knows(&id, 7, idle));
        assert!(
            !seen.knows(&id, 8, idle),
            "reused port by another PID must not skip QUIC sniffing"
        );
        let kept = seen.get(&id, 7, idle).unwrap();
        assert_eq!(kept.outcome.rule_id, "by-name");
        assert_eq!(kept.host.as_deref(), Some("by-name.example"));
        assert!(
            seen.get(&id, 8, idle).is_none(),
            "another app took the port"
        );

        seen.put(id, 7, outcome("a"), idle);
        seen.follow((1, 2));
        assert!(seen.get(&id, 7, idle).is_none(), "rules were reloaded");

        seen.put(id, 7, outcome("a"), idle);
        seen.follow((2, 2));
        assert!(
            seen.get(&id, 7, idle).is_none(),
            "new context generation clears cached verdicts"
        );

        seen.put(id, 7, outcome("a"), idle);
        std::thread::sleep(Duration::from_millis(5));
        assert!(!seen.knows(&id, 7, Duration::from_millis(1)));
        assert!(seen.get(&id, 7, Duration::from_millis(1)).is_none());
    }

    #[test]
    fn the_table_stays_bounded_and_evicts_lru() {
        let mut seen = UdpVerdicts::default();
        let dst: SocketAddr = "1.1.1.1:443".parse().unwrap();
        let idle = Duration::from_secs(60);
        let first = (SocketAddr::new(std::net::Ipv4Addr::from(0).into(), 1), dst);
        let second = (SocketAddr::new(std::net::Ipv4Addr::from(1).into(), 1), dst);
        for n in 0..MAX_FLOWS as u32 {
            let src = SocketAddr::new(std::net::Ipv4Addr::from(n).into(), 1);
            seen.put((src, dst), 1, outcome("a"), idle);
        }
        // Touch `first` so `second` becomes the least recently used entry.
        assert!(seen.get(&first, 1, idle).is_some());
        for n in MAX_FLOWS as u32..MAX_FLOWS as u32 + 10 {
            let src = SocketAddr::new(std::net::Ipv4Addr::from(n).into(), 1);
            seen.put((src, dst), 1, outcome("a"), idle);
        }
        assert_eq!(seen.flows.len(), MAX_FLOWS);
        assert_eq!(seen.order.len(), MAX_FLOWS);
        assert!(seen.knows(&first, 1, idle));
        assert!(!seen.knows(&second, 1, idle));
    }
}
