//! Select each UDP destination and node from one rules snapshot, before I/O.
use super::wire::{Datagram, Target};
use super::Session;
use crate::EngineContext;
use proxyfiter_core::{
    AdvancedProtectionConfig, CompiledRuleSnapshot, ConnectionRecord, ConnectionState,
    DnsAndLeakConfig, EngineMode, FlowQuery, Ipv6LeakPolicy, MatchOutcome, ProxyNode,
    ProxyProtocol, QuicFallbackPolicy, RuleAction, TransportProtocol, UdpPolicy,
};
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub(super) struct Policy {
    pub protection: Arc<AdvancedProtectionConfig>,
    pub dns: Arc<DnsAndLeakConfig>,
    rules: Arc<CompiledRuleSnapshot>,
}

impl Policy {
    pub fn load(ctx: &EngineContext) -> Self {
        Self {
            protection: ctx.protection.load_full(),
            dns: ctx.dns_cfg.load_full(),
            rules: ctx.rules.snapshot(),
        }
    }

    pub fn current(&self, ctx: &EngineContext) -> bool {
        Arc::ptr_eq(&self.protection, &ctx.protection.load())
            && Arc::ptr_eq(&self.dns, &ctx.dns_cfg.load())
            && Arc::ptr_eq(&self.rules, &ctx.rules.snapshot())
    }

    pub fn idle(&self) -> Duration {
        Duration::from_secs(self.dns.udp_session_timeout_secs.clamp(1, 86_400))
    }

    pub fn dns_check(
        &self,
        session: &Session,
        packet: &Datagram<'_>,
        proxied: bool,
    ) -> Option<&'static str> {
        if packet.target.port == 53 {
            return session.ctx.loop_guard.check_dns_query(
                packet.payload,
                proxied,
                &self.protection,
            );
        }
        None
    }

    fn record(&self, session: &Session, target: &Target) -> ConnectionRecord {
        let ip = target.ip();
        let process = &session.process;
        ConnectionRecord {
            id: super::super::next_connection_id(),
            timestamp_ms: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as u64,
            pid: process.pid,
            process_name: if process.name.is_empty() {
                "mixed-client".to_owned()
            } else {
                process.name.clone()
            },
            process_path: process.path.clone(),
            protocol: TransportProtocol::Udp,
            is_ipv6: ip.is_some_and(|ip| ip.is_ipv6()),
            src_addr: session.client.to_string(),
            dst_host: target.host.clone(),
            dst_ip: ip,
            dst_port: target.port,
            rule_name: String::new(),
            action_label: String::new(),
            engine_used: EngineMode::MixedInbound,
            nic_name: String::new(),
            up_bytes: 0,
            down_bytes: 0,
            rtt_ms: 0,
            lifetime_ms: 0,
            state: ConnectionState::Active,
        }
    }

    pub fn block(&self, session: &Session, target: &Target, reason: &str, eval_ns: u64) {
        let mut record = self.record(session, target);
        record.rule_name = reason.to_owned();
        record.action_label = RuleAction::Block.summary();
        record.state = ConnectionState::Blocked;
        session.ctx.telemetry.record_connection(record, eval_ns);
    }

    fn rejects(&self, port: u16, proxied: bool) -> bool {
        // Neither a bypass preference nor a protocol mismatch grants permission
        // to turn a winning Proxy/Block rule into an unbound Direct socket.
        let udp_blocked = match self.protection.udp_policy {
            UdpPolicy::BlockAllUdpOnRuleMatch => true,
            UdpPolicy::BlockQuic443OnRuleMatch => port == 443,
            UdpPolicy::BypassUdp => proxied,
            UdpPolicy::ProxyUdpViaSocks5 => !proxied,
        };
        udp_blocked
            || (port == 443
                && match self.dns.quic_policy {
                    QuicFallbackPolicy::DropUdp443ToForceTcp => true,
                    QuicFallbackPolicy::ProxyOverSocks5Udp => !proxied,
                    QuicFallbackPolicy::DirectUdp => proxied,
                })
    }

    pub fn permits_resolved(
        &self,
        session: &Session,
        target: &Target,
        ip: std::net::IpAddr,
        selected: &RuleAction,
    ) -> bool {
        // A Direct hostname can resolve into a CIDR governed by another rule.
        // Refuse the changed route without counting another hit or dialing it.
        if target.ip().is_some() {
            return true;
        }
        let outcome = self.rules.preview(&FlowQuery {
            process_name: &session.process.name,
            process_path: &session.process.path,
            dst_domain: Some(&target.host),
            dst_ip: Some(ip),
            dst_port: target.port,
            protocol: TransportProtocol::Udp,
        });
        outcome.action == *selected
    }

    pub fn blocks_ipv6(&self, target: &Target, upstream: SocketAddr) -> bool {
        self.protection.dns_ip_leak_protection
            && self.dns.ipv6_policy == Ipv6LeakPolicy::BlockIpv6WhenProxyIsV4
            && target.ip().is_some_and(|ip| ip.is_ipv6())
            && upstream.ip().to_canonical().is_ipv4()
    }
}

impl Session {
    pub(super) fn loop_check(&self, host: &str, port: u16) -> Option<&'static str> {
        [self.listener, self.relay, self.client]
            .into_iter()
            .find_map(|addr| self.ctx.loop_guard.check_listener_loop(host, port, addr))
    }
}

pub(super) struct Route {
    pub outcome: MatchOutcome,
    pub node: Option<ProxyNode>,
    pub record: ConnectionRecord,
}

impl Route {
    pub fn select(session: &Session, policy: &Policy, packet: &Datagram<'_>) -> Option<Self> {
        let target = &packet.target;
        let ip = target.ip();
        let outcome = policy.rules.evaluate(&FlowQuery {
            process_name: &session.process.name,
            process_path: &session.process.path,
            dst_domain: ip.is_none().then_some(target.host.as_str()),
            dst_ip: ip,
            dst_port: target.port,
            protocol: TransportProtocol::Udp,
        });
        let blocked = |reason: &str| {
            policy.block(session, target, reason, outcome.eval_ns);
            None
        };
        if let Some(reason) = session.loop_check(&target.host, target.port) {
            return blocked(reason);
        }
        let node = match &outcome.action {
            RuleAction::Block => return blocked(&outcome.rule_name),
            RuleAction::AdaptiveGroup { .. } => return blocked("unresolved UDP group"),
            RuleAction::Direct | RuleAction::DirectNic(_) => None,
            RuleAction::Proxy(id) => {
                let Some(node) = policy.rules.lookup_proxy(id) else {
                    return blocked("missing UDP proxy");
                };
                if node.protocol != ProxyProtocol::Socks5
                    || !node.supports_udp
                    || node.username.is_some()
                    || node.password.is_some()
                {
                    return blocked("UDP requires unauthenticated SOCKS5 with UDP enabled");
                }
                if let Some(reason) = session.loop_check(&node.host, node.port).or_else(|| {
                    session.ctx.loop_guard.check_upstream_loop(
                        &target.host,
                        target.port,
                        &node.host,
                        node.port,
                    )
                }) {
                    return blocked(reason);
                }
                Some(node)
            }
        };
        if policy.rejects(target.port, node.is_some()) {
            return blocked("UDP/QUIC policy");
        }
        if let Some(reason) = policy.dns_check(session, packet, node.is_some()) {
            return blocked(reason);
        }
        let mut record = policy.record(session, target);
        record.rule_name.clone_from(&outcome.rule_name);
        record.action_label = outcome.action.summary();
        record.nic_name = match &outcome.action {
            RuleAction::DirectNic(id) => id.clone(),
            _ => node
                .as_ref()
                .and_then(|node| node.bind_nic_id.clone())
                .unwrap_or_default(),
        };
        Some(Self {
            outcome,
            node,
            record,
        })
    }
}
