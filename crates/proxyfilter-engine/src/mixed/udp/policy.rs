//! Select each UDP destination and node from one rules snapshot, before I/O.
#[cfg(test)]
mod tests;

use super::wire::{Datagram, Target};
use super::Session;
use crate::EngineContext;
use proxyfilter_core::{
    is_multicast_or_link_local, AdvancedProtectionConfig, CompiledRuleSnapshot, ConnectionRecord,
    ConnectionState, DnsAndLeakConfig, FlowQuery, Ipv6LeakPolicy, MatchOutcome, MemLogCategory,
    MemLogLevel, ProxyNode, QuicFallbackPolicy, RuleAction, RuleSource, TransportProtocol,
    UdpPolicy,
};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[derive(Clone)]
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
            return session.published.ctx.loop_guard.check_dns_query(
                packet.payload,
                proxied,
                &self.protection,
            );
        }
        None
    }

    /// `announced` is the host name read from the datagrams, shown in place
    /// of the address.
    fn record(
        &self,
        session: &Session,
        target: &Target,
        announced: Option<&str>,
    ) -> ConnectionRecord {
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
            dst_host: announced.unwrap_or(&target.host).to_owned(),
            dst_ip: ip,
            dst_port: target.port,
            rule_name: String::new(),
            rule_source: RuleSource::User,
            action_label: String::new(),
            engine_used: session.published.mode,
            nic_name: String::new(),
            up_bytes: 0,
            down_bytes: 0,
            rtt_ms: 0,
            lifetime_ms: 0,
            state: ConnectionState::Active,
            failure: None,
        }
    }

    pub fn block(
        &self,
        session: &Session,
        target: &Target,
        announced: Option<&str>,
        (source, reason): (RuleSource, &str),
        eval_ns: u64,
        action: &RuleAction,
    ) {
        let mut record = self.record(session, target, announced);
        record.rule_source = source;
        record.rule_name = reason.to_owned();
        record.action_label = RuleAction::Block.summary();
        // A direct destination denied by UDP, DNS or loop policy must follow
        // the same privacy setting as an established or failed direct flow.
        session
            .published
            .ctx
            .telemetry
            .begin_flow(
                record,
                eval_ns,
                action,
                self.protection.handle_direct_connections,
            )
            .block();
    }

    fn rejects(&self, port: u16, proxied: bool) -> bool {
        // Neither a bypass preference nor a protocol mismatch grants permission
        // to turn a winning Proxy/Block rule into an unbound Direct socket.
        let udp_blocked = match self.protection.udp_policy {
            UdpPolicy::FollowRules => false,
            UdpPolicy::BlockAllUdpOnRuleMatch => true,
            UdpPolicy::BlockQuic443OnRuleMatch => port == 443,
            UdpPolicy::BypassUdp => proxied,
            UdpPolicy::ProxyUdpViaSocks5 => !proxied,
        };
        udp_blocked
            || (port == 443
                && match self.dns.quic_policy {
                    QuicFallbackPolicy::FollowRules => false,
                    QuicFallbackPolicy::DropUdp443ToForceTcp => true,
                    QuicFallbackPolicy::ProxyOverSocks5Udp => !proxied,
                    QuicFallbackPolicy::DirectUdp => proxied,
                })
    }

    pub fn invalid_address(&self, ip: IpAddr) -> bool {
        let ip = ip.to_canonical();
        ip.is_unspecified()
            || ip.is_multicast()
            || ip == Ipv4Addr::BROADCAST
            || (self.dns.bypass_lan_multicast && is_multicast_or_link_local(ip))
    }

    pub fn permits_resolved(
        &self,
        session: &Session,
        target: &Target,
        ip: IpAddr,
        selected: &RuleAction,
    ) -> bool {
        // A Direct hostname can resolve into a CIDR governed by another rule.
        // Refuse the changed route without counting another hit or dialing it.
        if target.ip().is_some() {
            return true;
        }
        let outcome = super::super::port::evaluate(
            session.published.ctx.port.as_deref(),
            &self.rules,
            &FlowQuery {
                process_name: &session.process.name,
                process_path: &session.process.path,
                dst_domain: Some(&target.host),
                dst_ip: Some(ip),
                dst_port: target.port,
                protocol: TransportProtocol::Udp,
            },
            false,
        );
        outcome.action == *selected
    }

    pub fn blocks_ipv6(&self, target: &Target, upstream: IpAddr) -> bool {
        self.protection.dns_ip_leak_protection
            && self.dns.ipv6_policy == Ipv6LeakPolicy::BlockIpv6WhenProxyIsV4
            && target.ip().is_some_and(|ip| ip.is_ipv6())
            && upstream.to_canonical().is_ipv4()
    }
}

impl Session {
    pub(super) fn loop_check(&self, host: &str, port: u16) -> Option<&'static str> {
        [self.listener, self.relay, self.client]
            .into_iter()
            .find_map(|addr| {
                self.published
                    .ctx
                    .loop_guard
                    .check_listener_loop(host, port, addr)
            })
    }
}

// Only guard codes enter this mapping, never a user-supplied rule name.
pub(super) fn guard_reason(code: &'static str) -> (RuleSource, &'static str) {
    match code {
        "self-listen-port-loop" => (RuleSource::UdpListenerLoop, "UDP 本机端口环回"),
        "upstream-socket-loop" => (RuleSource::UdpUpstreamLoop, "UDP 上游环回"),
        "dns-type-blocked" => (RuleSource::DnsTypeBlocked, "DNS 查询类型被阻止"),
        "invalid-dns-question" => (RuleSource::InvalidDnsQuestion, "DNS 查询无效"),
        "dns-question-loop" => (RuleSource::DnsQuestionLoop, "DNS 重复查询"),
        _ => (RuleSource::UdpGuard, code),
    }
}

pub(super) struct Route {
    pub outcome: MatchOutcome,
    pub node: Option<ProxyNode>,
    pub record: ConnectionRecord,
    /// What a proxy is asked for instead of the client's address: the host
    /// name inside the datagrams, when that name decided the route.
    pub named: Option<Target>,
}

impl Policy {
    /// Whether the host name inside a client's datagrams could change what
    /// happens to a destination given by address.
    pub fn wants_host(&self, session: &Session, target: &Target) -> bool {
        let ctx = &session.published.ctx;
        let process = &session.process;
        ctx.port.as_ref().is_none_or(|p| p.config.follow_rules)
            && target.ip().is_some_and(|ip| {
                crate::sniff::policy_wants_host(
                    &self.dns,
                    &ctx.loop_guard,
                    &self.rules,
                    (process.pid, &process.name, &process.path),
                    SocketAddr::new(ip, target.port),
                    TransportProtocol::Udp,
                )
            })
    }

    /// Preview the route action without bumping rule hit counters or group cursors.
    pub fn preview_action(
        &self,
        session: &Session,
        target: &Target,
        announced: Option<&str>,
    ) -> MatchOutcome {
        let ip = target.ip();
        super::super::port::evaluate(
            session.published.ctx.port.as_deref(),
            &self.rules,
            &FlowQuery {
                process_name: &session.process.name,
                process_path: &session.process.path,
                dst_domain: ip.is_none().then_some(&*target.host).or(announced),
                dst_ip: ip,
                dst_port: target.port,
                protocol: TransportProtocol::Udp,
            },
            false,
        )
    }
}

impl Route {
    pub fn select(
        session: &Session,
        policy: &Policy,
        packet: &Datagram<'_>,
        announced: Option<&str>,
    ) -> Option<Self> {
        let target = &packet.target;
        let ip = target.ip();
        let decide = |domain: Option<&str>, count: bool| {
            super::super::port::evaluate(
                session.published.ctx.port.as_deref(),
                &policy.rules,
                &FlowQuery {
                    process_name: &session.process.name,
                    process_path: &session.process.path,
                    dst_domain: domain,
                    dst_ip: ip,
                    dst_port: target.port,
                    protocol: TransportProtocol::Udp,
                },
                count,
            )
        };
        let domain = ip.is_none().then_some(&*target.host).or(announced);
        let auto_bypass = session
            .published
            .ctx
            .loop_guard
            .auto_bypass_kind(
                &policy.dns,
                &policy.rules,
                session.process.pid,
                &session.process.name,
                &session.process.path,
                target.port,
            )
            .filter(|_| {
                session
                    .published
                    .ctx
                    .port
                    .as_ref()
                    .is_none_or(|p| p.config.follow_rules && p.config.outbound_nic_id.is_none())
            })
            .and_then(|kind| {
                let preview = decide(domain, false);
                crate::LoopGuard::bypass_applies(kind, &policy.rules, &preview)
                    .then_some(kind.reason())
            });
        let outcome = if let Some(reason) = auto_bypass {
            let (rule_name, tag) = reason.labels();
            session.published.ctx.telemetry.mem_logs().push(
                MemLogLevel::Info,
                MemLogCategory::Bypass,
                if session.process.name.is_empty() {
                    "mixed-client"
                } else {
                    &session.process.name
                },
                format!(
                    "UDP bypass ({tag}) -> {}:{} -> Direct",
                    target.host, target.port
                ),
            );
            MatchOutcome {
                rule_id: "auto-bypass".into(),
                rule_name: rule_name.into(),
                rule_source: RuleSource::LoopGuard,
                action: RuleAction::Direct,
                via_nic: None,
                nic_missing_policy: Default::default(),
                eval_ns: 0,
            }
        } else {
            decide(domain, true)
        };
        let by_name = matches!(outcome.action, RuleAction::Proxy(_))
            && announced.is_some()
            && decide(None, false).rule_id != outcome.rule_id;
        let proc_name = if session.process.name.is_empty() {
            "mixed-client"
        } else {
            &session.process.name
        };
        let blocked = |reason: (RuleSource, &str)| {
            if matches!(
                reason.0,
                RuleSource::UdpListenerLoop | RuleSource::UdpUpstreamLoop
            ) && session.process.pid != 0
                && session
                    .published
                    .ctx
                    .loop_guard
                    .learn_looping_pid(&policy.rules, session.process.pid)
            {
                session.published.ctx.telemetry.mem_logs().push(
                    MemLogLevel::Info,
                    MemLogCategory::Bypass,
                    proc_name,
                    format!(
                        "Adaptive loop guard: PID {} quarantined to Direct (10m)",
                        session.process.pid
                    ),
                );
            }
            session.published.ctx.telemetry.mem_logs().push(
                MemLogLevel::Warn,
                MemLogCategory::Bypass,
                proc_name,
                format!(
                    "UDP blocked -> {}:{}: {}",
                    target.host, target.port, reason.1
                ),
            );
            policy.block(
                session,
                target,
                announced,
                reason,
                outcome.eval_ns,
                &outcome.action,
            );
            None
        };
        if let Some(reason) = session.loop_check(&target.host, target.port) {
            return blocked(guard_reason(reason));
        }
        if ip.is_some_and(|ip| policy.invalid_address(ip)) {
            return blocked((RuleSource::UdpNonUnicast, "UDP 目标不符合单播地址策略"));
        }
        let node = match &outcome.action {
            RuleAction::Block => return blocked((outcome.rule_source, &outcome.rule_name)),
            RuleAction::AdaptiveGroup { .. } => {
                return blocked((RuleSource::UdpNoCandidate, "UDP 分组未选出节点"))
            }
            RuleAction::Direct | RuleAction::DirectNic(_) => None,
            RuleAction::Proxy(id) => {
                let Some(node) = policy.rules.lookup_proxy(id) else {
                    return blocked((RuleSource::UdpMissingProxy, "UDP 代理节点不存在"));
                };
                if !node.supports_udp
                    || !node.protocol.supports_mixed_udp()
                    || node.auth_issue().is_some()
                {
                    return blocked((
                        RuleSource::UdpUnsupportedProxy,
                        "UDP 仅支持已启用 UDP 的 SOCKS5 或 Shadowsocks 节点",
                    ));
                }
                if let Some(reason) = session.loop_check(&node.host, node.port).or_else(|| {
                    session.published.ctx.loop_guard.check_upstream_loop(
                        &target.host,
                        target.port,
                        &node.host,
                        node.port,
                    )
                }) {
                    return blocked(guard_reason(reason));
                }
                Some(node)
            }
        };
        if auto_bypass.is_none() && policy.rejects(target.port, node.is_some()) {
            return blocked((RuleSource::UdpPolicy, "UDP / QUIC 策略限制"));
        }
        if let Some(reason) = policy.dns_check(session, packet, node.is_some()) {
            return blocked(guard_reason(reason));
        }
        if auto_bypass.is_none() {
            session.published.ctx.telemetry.mem_logs().push(
                MemLogLevel::Info,
                MemLogCategory::Connection,
                proc_name,
                format!(
                    "UDP {}:{} [{}] -> {}",
                    target.host,
                    target.port,
                    outcome.rule_name,
                    outcome.action.summary()
                ),
            );
        }
        let mut record = policy.record(session, target, announced);
        record.rule_name.clone_from(&outcome.rule_name);
        record.rule_source = outcome.rule_source;
        record.action_label = outcome.action.summary();
        record.nic_name = match &outcome.action {
            RuleAction::DirectNic(id) => id.clone(),
            _ => outcome
                .via_nic
                .clone()
                .or_else(|| node.as_ref().and_then(|node| node.bind_nic_id.clone()))
                .unwrap_or_default(),
        };
        let named = announced.filter(|_| by_name).map(|host| Target {
            host: host.to_owned(),
            port: target.port,
        });
        Some(Self {
            outcome,
            node,
            record,
            named,
        })
    }
}
