//! Select each UDP destination and node from one rules snapshot, before I/O.
#[cfg(test)]
mod tests;

use super::wire::{Datagram, Target};
use super::Session;
use crate::EngineContext;
use proxyfilter_core::{
    is_multicast_or_link_local, AdvancedProtectionConfig, AutoBypassReason, CompiledRuleSnapshot,
    ConnectionRecord, ConnectionState, DnsAndLeakConfig, FlowQuery, Ipv6LeakPolicy, MatchOutcome,
    MemLogCategory, MemLogLevel, NicMissingPolicy, ProxyGroupStrategy, ProxyNode,
    QuicFallbackPolicy, RuleAction, RuleSource, TransportProtocol, UdpPolicy, UpstreamRoute,
};
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Shared upstream transport identity for proxied Full-Cone EIM reuse within
/// one client `UDP ASSOCIATE` session.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub(super) struct ProxyTransportKey {
    pub node_id: String,
    pub via_nic: Option<String>,
    pub nic_missing_policy: NicMissingPolicy,
    pub endpoint_sig: u64,
}

/// Stable per-flow routing fingerprint used to decide whether an existing UDP
/// flow can survive a policy/rules hot reload without dropping its upstream.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct FlowFingerprint {
    pub action: RuleAction,
    pub effective_nic: Option<String>,
    pub nic_missing_policy: NicMissingPolicy,
    pub node_sig: Option<u64>,
    pub sticky_group_id: Option<String>,
    pub auto_bypass: bool,
    pub named: Option<Target>,
    pub is_quic: bool,
}

/// Compute a stable hash of a proxy node's dial/auth/protocol/DNS settings,
/// deliberately excluding volatile probe observations (`healthy`, `latency_ms`).
pub(super) fn node_endpoint_sig(node: &ProxyNode) -> u64 {
    let mut h = DefaultHasher::new();
    std::mem::discriminant(&node.protocol).hash(&mut h);
    let bare_host = node
        .host
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(&node.host);
    bare_host.to_ascii_lowercase().hash(&mut h);
    node.port.hash(&mut h);
    node.username.hash(&mut h);
    node.password.hash(&mut h);
    node.ipsec_psk.hash(&mut h);
    node.cipher.hash(&mut h);
    node.supports_udp.hash(&mut h);
    node.bind_nic_id.hash(&mut h);
    node.dns.hash(&mut h);
    h.finish()
}

/// [`node_endpoint_sig`] over every hop, entry first, so a change to any hop of
/// a chain opens a new transport.
pub(super) fn route_endpoint_sig(route: &UpstreamRoute) -> u64 {
    let mut h = DefaultHasher::new();
    for node in route.via.iter().chain(std::iter::once(&route.exit)) {
        node_endpoint_sig(node).hash(&mut h);
    }
    h.finish()
}

use crate::tun::stack::looks_like_quic_packet;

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

    /// Return the policy block detail, restricting port-443 QUIC policies
    /// (`DropUdp443ToForceTcp`, `BlockQuic443OnRuleMatch`, `ProxyOverSocks5Udp`,
    /// `DirectUdp`) to payloads identified as QUIC when `is_quic` is provided.
    fn reject_detail_for(
        &self,
        port: u16,
        proxied: bool,
        is_quic: Option<bool>,
    ) -> Option<&'static str> {
        let quic_match = port == 443 && is_quic.unwrap_or(true);
        // Neither a bypass preference nor a protocol mismatch grants permission
        // to turn a winning Proxy/Block rule into an unbound Direct socket.
        match self.protection.udp_policy {
            UdpPolicy::FollowRules => {}
            UdpPolicy::BlockAllUdpOnRuleMatch => {
                return Some("UDP 策略已阻止全部 UDP (BlockAllUdpOnRuleMatch)");
            }
            UdpPolicy::BlockQuic443OnRuleMatch if quic_match => {
                return Some("UDP 策略已阻止 UDP:443 (BlockQuic443OnRuleMatch)");
            }
            UdpPolicy::BlockQuic443OnRuleMatch => {}
            UdpPolicy::BypassUdp if proxied => {
                return Some("UDP 策略禁止经代理转发 (BypassUdp)");
            }
            UdpPolicy::BypassUdp => {}
            UdpPolicy::ProxyUdpViaSocks5 if !proxied => {
                return Some("UDP 策略禁止直连转发 (ProxyUdpViaSocks5)");
            }
            UdpPolicy::ProxyUdpViaSocks5 => {}
        }
        if quic_match {
            match self.dns.quic_policy {
                QuicFallbackPolicy::FollowRules => {}
                QuicFallbackPolicy::DropUdp443ToForceTcp => {
                    return Some("QUIC 回退策略已丢弃 UDP:443 (DropUdp443ToForceTcp)");
                }
                QuicFallbackPolicy::ProxyOverSocks5Udp if !proxied => {
                    return Some("QUIC 策略禁止 UDP:443 直连 (ProxyOverSocks5Udp)");
                }
                QuicFallbackPolicy::ProxyOverSocks5Udp => {}
                QuicFallbackPolicy::DirectUdp if proxied => {
                    return Some("QUIC 策略禁止 UDP:443 走代理 (DirectUdp)");
                }
                QuicFallbackPolicy::DirectUdp => {}
            }
        }
        None
    }

    #[cfg(test)]
    fn rejects(&self, port: u16, proxied: bool) -> bool {
        self.reject_detail_for(port, proxied, None).is_some()
    }

    pub fn invalid_address(&self, ip: IpAddr) -> bool {
        let ip = ip.to_canonical();
        ip.is_unspecified()
            || ip.is_multicast()
            || ip == Ipv4Addr::BROADCAST
            || (self.dns.bypass_lan_multicast && is_multicast_or_link_local(ip))
    }

    /// A `geoip:` rule needs the address behind a name before matching.
    pub async fn learn_address(&self, session: &Session, target: &Target) {
        // A port with its own fixed route does not ask the rules.
        let fixed = session
            .published
            .ctx
            .port
            .as_ref()
            .is_some_and(|p| !p.config.follow_rules);
        if fixed || target.ip().is_some() {
            return;
        }
        let query = FlowQuery {
            process_name: &session.process.name,
            process_path: &session.process.path,
            dst_domain: Some(&target.host),
            dst_ip: None,
            dst_port: target.port,
            protocol: TransportProtocol::Udp,
        };
        crate::dns::learn_for(&self.rules, &query).await;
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

    fn stored_proxy_target<'a>(
        &'a self,
        session: &'a Session,
        outcome: &MatchOutcome,
    ) -> Option<&'a str> {
        if let Some(port) = session.published.ctx.port.as_deref() {
            if !port.config.follow_rules {
                return port.config.proxy_id.as_deref();
            }
        }
        if outcome.rule_id == "default" {
            return match self.rules.fallback_action() {
                RuleAction::Proxy(id) => Some(id.as_str()),
                _ => None,
            };
        }
        if outcome.rule_source == RuleSource::User {
            if let Some(rule) = self.rules.rules().iter().find(|r| r.id == outcome.rule_id) {
                let stored = rule.udp_action.as_ref().unwrap_or(&rule.action);
                if let RuleAction::Proxy(id) = stored {
                    return Some(id.as_str());
                }
            }
        }
        None
    }

    /// Return the ID of the winning `LoadBalance` or `Random` group if `outcome`
    /// selected a node through one, so hot-reload revalidation can keep sticky
    /// flows alive while their bound member remains eligible.
    fn sticky_group_id(&self, session: &Session, outcome: &MatchOutcome) -> Option<String> {
        let current = self.stored_proxy_target(session, outcome)?;
        self.find_nested_sticky_group(current, 0)
    }

    fn find_nested_sticky_group(&self, id: &str, depth: usize) -> Option<String> {
        if depth >= 8 {
            return None;
        }
        let group = self.rules.lookup_group(id)?;
        match group.strategy {
            ProxyGroupStrategy::LoadBalance | ProxyGroupStrategy::Random => Some(group.id),
            ProxyGroupStrategy::Manual => {
                let next = group
                    .selected_member
                    .as_deref()
                    .or_else(|| group.members.first().map(String::as_str))?;
                self.find_nested_sticky_group(next, depth + 1)
            }
            _ => None,
        }
    }

    /// Collect compatible UDP member nodes (and their effective group NIC) for a
    /// `LoadBalance` / `Random` group and verify whether `node_id` is still in
    /// the group's eligible selection pool.
    fn sticky_group_member_nic(&self, group_id: &str, node_id: &str) -> Option<Option<String>> {
        let group = self.rules.lookup_group(group_id)?;
        if !matches!(
            group.strategy,
            ProxyGroupStrategy::LoadBalance | ProxyGroupStrategy::Random
        ) {
            return None;
        }
        let mut candidates = Vec::new();
        self.collect_udp_group_members(
            &group.members,
            group.bind_nic_id.as_deref(),
            0,
            &mut candidates,
        );
        if candidates.is_empty() {
            return None;
        }
        let any_healthy = candidates.iter().any(|(_, healthy, _, _)| *healthy);
        let any_unprobed = candidates.iter().any(|(_, _, lat, _)| lat.is_none());
        candidates.into_iter().find_map(|(id, healthy, lat, nic)| {
            let eligible = if any_healthy {
                healthy
            } else if any_unprobed {
                lat.is_none()
            } else {
                true
            };
            (eligible && id == node_id).then_some(nic)
        })
    }

    fn collect_udp_group_members(
        &self,
        members: &[String],
        inherited_nic: Option<&str>,
        depth: usize,
        out: &mut Vec<(String, bool, Option<u32>, Option<String>)>,
    ) {
        if depth >= 8 {
            return;
        }
        for member_id in members {
            if let Some(node) = self.rules.lookup_proxy(member_id) {
                if node.supports_udp
                    && node.protocol.supports_mixed_udp()
                    && node.auth_issue().is_none()
                {
                    let nic = inherited_nic
                        .map(str::to_owned)
                        .or_else(|| node.bind_nic_id.clone());
                    out.push((node.id, node.healthy, node.latency_ms, nic));
                }
            } else if let Some(sub) = self.rules.lookup_group(member_id) {
                let nic = inherited_nic.or(sub.bind_nic_id.as_deref());
                self.collect_udp_group_members(&sub.members, nic, depth + 1, out);
            } else if let Some(route) = self
                .rules
                .lookup_route_for(member_id, TransportProtocol::Udp)
                .filter(UpstreamRoute::carries_udp)
            {
                let nic = inherited_nic
                    .map(str::to_owned)
                    .or_else(|| route.entry().bind_nic_id.clone());
                let (healthy, latency) = self
                    .rules
                    .chain_observation(member_id)
                    .unwrap_or((true, None));
                out.push((member_id.clone(), healthy, latency, nic));
            }
        }
    }

    fn rule_or_port_nic(&self, session: &Session, outcome: &MatchOutcome) -> Option<String> {
        if let Some(port) = session.published.ctx.port.as_deref() {
            if let Some(nic) = port.config.outbound_nic_id.as_ref() {
                return Some(nic.clone());
            }
            if !port.config.follow_rules {
                return None;
            }
        }
        if outcome.rule_source == RuleSource::User {
            if let Some(rule) = self.rules.rules().iter().find(|r| r.id == outcome.rule_id) {
                return rule.via_nic_for(TransportProtocol::Udp).map(str::to_owned);
            }
        }
        None
    }

    fn compute_auto_bypass(
        &self,
        session: &Session,
        target: &Target,
        domain: Option<&str>,
    ) -> Option<AutoBypassReason> {
        let ip = target.ip();
        session
            .published
            .ctx
            .loop_guard
            .auto_bypass_kind(
                &self.dns,
                &self.rules,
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
                let preview = super::super::port::evaluate(
                    session.published.ctx.port.as_deref(),
                    &self.rules,
                    &FlowQuery {
                        process_name: &session.process.name,
                        process_path: &session.process.path,
                        dst_domain: domain,
                        dst_ip: ip,
                        dst_port: target.port,
                        protocol: TransportProtocol::Udp,
                    },
                    false,
                );
                crate::LoopGuard::bypass_applies(kind, &self.rules, &preview)
                    .then_some(kind.reason())
            })
    }

    /// Revalidate an existing flow against this policy snapshot without bumping
    /// rule hit counters or group round-robin cursors.
    pub fn revalidate_flow(
        &self,
        session: &Session,
        target: &Target,
        announced: Option<&str>,
        resolved_ip: Option<IpAddr>,
        fp: &FlowFingerprint,
    ) -> bool {
        let ip = target.ip();
        if session.loop_check(&target.host, target.port).is_some() {
            return false;
        }
        if ip.is_some_and(|ip| self.invalid_address(ip)) {
            return false;
        }
        let domain = ip.is_none().then_some(&*target.host).or(announced);
        let auto_bypass = self.compute_auto_bypass(session, target, domain).is_some();
        if auto_bypass != fp.auto_bypass {
            return false;
        }
        let decide = |dom: Option<&str>| {
            super::super::port::evaluate(
                session.published.ctx.port.as_deref(),
                &self.rules,
                &FlowQuery {
                    process_name: &session.process.name,
                    process_path: &session.process.path,
                    dst_domain: dom,
                    dst_ip: ip,
                    dst_port: target.port,
                    protocol: TransportProtocol::Udp,
                },
                false,
            )
        };
        let outcome = if auto_bypass {
            MatchOutcome {
                rule_id: "auto-bypass".into(),
                rule_name: String::new(),
                rule_source: RuleSource::LoopGuard,
                action: RuleAction::Direct,
                via_nic: None,
                nic_missing_policy: Default::default(),
                eval_ns: 0,
            }
        } else {
            decide(domain)
        };
        let by_name = matches!(outcome.action, RuleAction::Proxy(_))
            && announced.is_some()
            && decide(None).rule_id != outcome.rule_id;
        let expected_named = announced.filter(|_| by_name).map(|host| Target {
            host: host.to_owned(),
            port: target.port,
        });
        if expected_named != fp.named {
            return false;
        }
        match &fp.action {
            RuleAction::Direct | RuleAction::DirectNic(_) => {
                if outcome.action != fp.action
                    || outcome.nic_missing_policy != fp.nic_missing_policy
                {
                    return false;
                }
                if !auto_bypass
                    && self
                        .reject_detail_for(target.port, false, Some(fp.is_quic))
                        .is_some()
                {
                    return false;
                }
                if ip.is_none() {
                    if let Some(peer_ip) = resolved_ip {
                        if self.invalid_address(peer_ip)
                            || !self.permits_resolved(session, target, peer_ip, &outcome.action)
                        {
                            return false;
                        }
                    }
                }
                true
            }
            RuleAction::Proxy(node_id) => {
                let RuleAction::Proxy(preview_id) = &outcome.action else {
                    return false;
                };
                if outcome.nic_missing_policy != fp.nic_missing_policy {
                    return false;
                }
                let Some(route) = self
                    .rules
                    .lookup_route_for(node_id, TransportProtocol::Udp)
                    .filter(UpstreamRoute::carries_udp)
                else {
                    return false;
                };
                if Some(route_endpoint_sig(&route)) != fp.node_sig {
                    return false;
                }
                let node = route.entry();
                let effective_nic = if preview_id.as_str() == node_id.as_str() {
                    outcome.via_nic.clone().or_else(|| node.bind_nic_id.clone())
                } else {
                    let current_sticky = self.sticky_group_id(session, &outcome);
                    let Some(group_id) = current_sticky
                        .as_deref()
                        .filter(|_| current_sticky == fp.sticky_group_id)
                    else {
                        return false;
                    };
                    let Some(group_member_nic) = self.sticky_group_member_nic(group_id, node_id)
                    else {
                        return false;
                    };
                    self.rule_or_port_nic(session, &outcome)
                        .or(group_member_nic)
                        .or_else(|| node.bind_nic_id.clone())
                };
                if effective_nic != fp.effective_nic {
                    return false;
                }
                if route_loop_check(session, target, &route).is_some() {
                    return false;
                }
                if !auto_bypass
                    && self
                        .reject_detail_for(target.port, true, Some(fp.is_quic))
                        .is_some()
                {
                    return false;
                }
                if resolved_ip.is_some_and(|up_ip| self.blocks_ipv6(target, up_ip)) {
                    return false;
                }
                true
            }
            RuleAction::Block | RuleAction::AdaptiveGroup { .. } => false,
        }
    }

    /// Safety gate for unsolicited Full-Cone EIF replies from external peers on
    /// a shared proxied transport.
    pub fn permits_eif_reply(
        &self,
        session: &Session,
        source: &Target,
        upstream_ip: IpAddr,
    ) -> bool {
        self.permits_proxy_reply(session, source, upstream_ip, true, None)
    }

    /// Safety gate for a domain-to-IP fallback match on a single named flow:
    /// still blocks loopback/link-local/local-service/IPv6-leak replies and any
    /// explicit non-default `Block` rule targeting the replying IP, while
    /// allowing the resolved server IP when only the catch-all default is `Block`.
    pub fn permits_named_reply(
        &self,
        session: &Session,
        source: &Target,
        upstream_ip: IpAddr,
        is_quic: bool,
    ) -> bool {
        self.permits_proxy_reply(session, source, upstream_ip, false, Some(is_quic))
    }

    fn permits_proxy_reply(
        &self,
        session: &Session,
        source: &Target,
        upstream_ip: IpAddr,
        block_on_default: bool,
        is_quic: Option<bool>,
    ) -> bool {
        let Some(ip) = source.ip() else {
            return false;
        };
        if session.loop_check(&source.host, source.port).is_some() {
            return false;
        }
        if self.invalid_address(ip) {
            return false;
        }
        if crate::mixed::port::refuse_local_service(session.client.ip(), session.listener, ip)
            .is_some()
        {
            return false;
        }
        if self.blocks_ipv6(source, upstream_ip) {
            return false;
        }
        let outcome = self.preview_action(session, source, None);
        if (block_on_default || outcome.rule_id != "default")
            && matches!(
                outcome.action,
                RuleAction::Block | RuleAction::AdaptiveGroup { .. }
            )
        {
            return false;
        }
        self.reject_detail_for(source.port, true, is_quic).is_none()
    }
}

fn route_loop_check(
    session: &Session,
    target: &Target,
    route: &UpstreamRoute,
) -> Option<&'static str> {
    route
        .via
        .iter()
        .chain(std::iter::once(&route.exit))
        .find_map(|hop| {
            session.loop_check(&hop.host, hop.port).or_else(|| {
                session.published.ctx.loop_guard.check_upstream_loop(
                    &target.host,
                    target.port,
                    &hop.host,
                    hop.port,
                )
            })
        })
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
    pub node: Option<UpstreamRoute>,
    pub record: ConnectionRecord,
    /// What a proxy is asked for instead of the client's address: the host
    /// name inside the datagrams, when that name decided the route.
    pub named: Option<Target>,
    /// Sniffed QUIC host name (if any) used to re-evaluate policy on reload.
    pub announced: Option<String>,
    /// Revalidation fingerprint for single-flow hot-reload survival.
    pub fingerprint: FlowFingerprint,
    /// Shared upstream transport key for proxied Full-Cone EIM reuse.
    pub transport_key: Option<ProxyTransportKey>,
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
        let auto_bypass = policy.compute_auto_bypass(session, target, domain);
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
        let blocked = |reason: (RuleSource, &str), log_detail: Option<String>| {
            let detail = log_detail.as_deref().unwrap_or(reason.1);
            session.published.ctx.telemetry.mem_logs().push(
                MemLogLevel::Warn,
                MemLogCategory::Bypass,
                proc_name,
                format!("UDP blocked -> {}:{}: {detail}", target.host, target.port),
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
            return blocked(guard_reason(reason), None);
        }
        if ip.is_some_and(|ip| policy.invalid_address(ip)) {
            return blocked(
                (RuleSource::UdpNonUnicast, "UDP 目标不符合单播地址策略"),
                None,
            );
        }
        let node = match &outcome.action {
            RuleAction::Block => return blocked((outcome.rule_source, &outcome.rule_name), None),
            RuleAction::AdaptiveGroup { .. } => {
                return blocked((RuleSource::UdpNoCandidate, "UDP 分组未选出节点"), None)
            }
            RuleAction::Direct | RuleAction::DirectNic(_) => None,
            RuleAction::Proxy(id) => {
                let Some(route) = policy.rules.lookup_route_for(id, TransportProtocol::Udp) else {
                    return blocked((RuleSource::UdpMissingProxy, "UDP 代理节点不存在"), None);
                };
                if !route.carries_udp() {
                    return blocked(
                        (
                            RuleSource::UdpUnsupportedProxy,
                            "UDP 仅支持已启用 UDP 的 SOCKS5、Shadowsocks 或 L2TP 节点",
                        ),
                        None,
                    );
                }
                if let Some(reason) = route_loop_check(session, target, &route) {
                    return blocked(guard_reason(reason), None);
                }
                Some(route)
            }
        };
        let is_quic = looks_like_quic_packet(packet.payload);
        if auto_bypass.is_none() {
            if let Some(detail) =
                policy.reject_detail_for(target.port, node.is_some(), Some(is_quic))
            {
                return blocked(
                    (RuleSource::UdpPolicy, "UDP / QUIC 策略限制"),
                    Some(detail.to_owned()),
                );
            }
        }
        if let Some(reason) = policy.dns_check(session, packet, node.is_some()) {
            return blocked(guard_reason(reason), None);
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
        let effective_nic = match &outcome.action {
            RuleAction::DirectNic(id) => Some(id.clone()),
            _ => outcome.via_nic.clone().or_else(|| {
                node.as_ref()
                    .and_then(|route| route.entry().bind_nic_id.clone())
            }),
        };
        record.nic_name = effective_nic.clone().unwrap_or_default();
        let named = announced.filter(|_| by_name).map(|host| Target {
            host: host.to_owned(),
            port: target.port,
        });
        let node_sig = node.as_ref().map(route_endpoint_sig);
        let sticky_group_id = if auto_bypass.is_none() && node.is_some() {
            policy.sticky_group_id(session, &outcome)
        } else {
            None
        };
        let transport_key = node.as_ref().map(|route| ProxyTransportKey {
            node_id: match &outcome.action {
                RuleAction::Proxy(id) => id.clone(),
                _ => route.exit.id.clone(),
            },
            via_nic: effective_nic.clone(),
            nic_missing_policy: outcome.nic_missing_policy,
            endpoint_sig: node_sig.unwrap_or(0),
        });
        let fingerprint = FlowFingerprint {
            action: outcome.action.clone(),
            effective_nic,
            nic_missing_policy: outcome.nic_missing_policy,
            node_sig,
            sticky_group_id,
            auto_bypass: auto_bypass.is_some(),
            named: named.clone(),
            is_quic,
        };
        Some(Self {
            outcome,
            node,
            record,
            named,
            announced: announced.map(str::to_owned),
            fingerprint,
            transport_key,
        })
    }
}

#[cfg(test)]
mod policy_regression_tests {
    use super::super::super::{ClientProcess, Published};
    use super::*;
    use arc_swap::ArcSwap;
    use proxyfilter_core::{DefaultRulePolicy, EngineMode, ProxyChain, ProxyProtocol, Tables};

    fn make_session(ctx: Arc<EngineContext>, listener: SocketAddr) -> Session {
        let published = Arc::new(Published {
            mode: EngineMode::MixedInbound,
            ctx,
        });
        Session {
            active: Arc::new(ArcSwap::from(Arc::clone(&published))),
            published,
            process: ClientProcess::default(),
            listener,
            relay: "127.0.0.1:40001".parse().unwrap(),
            client: "127.0.0.1:40002".parse().unwrap(),
        }
    }

    fn udp_node(id: &str, host: &str, port: u16) -> ProxyNode {
        ProxyNode {
            ipsec_psk: None,
            id: id.into(),
            name: id.into(),
            host: host.into(),
            port,
            protocol: ProxyProtocol::Socks5,
            supports_udp: true,
            username: None,
            password: None,
            cipher: None,
            tls_skip_verify: false,
            bind_nic_id: None,
            dns: Vec::new(),
            latency_ms: None,
            healthy: true,
            tags: Vec::new(),
        }
    }

    #[test]
    fn permits_named_reply_allows_non_quic_udp_443_under_quic_policies() {
        let ctx = crate::transparent::tests::ctx(RuleAction::Block);
        let session = make_session(Arc::clone(&ctx), "127.0.0.1:17890".parse().unwrap());
        let source = Target {
            host: "203.0.113.9".into(),
            port: 443,
        };
        let upstream_ip: IpAddr = "203.0.113.1".parse().unwrap();

        for (udp_policy, quic_policy) in [
            (
                UdpPolicy::FollowRules,
                QuicFallbackPolicy::DropUdp443ToForceTcp,
            ),
            (
                UdpPolicy::BlockQuic443OnRuleMatch,
                QuicFallbackPolicy::FollowRules,
            ),
        ] {
            let policy = Policy {
                protection: Arc::new(AdvancedProtectionConfig {
                    udp_policy,
                    ..Default::default()
                }),
                dns: Arc::new(DnsAndLeakConfig {
                    quic_policy,
                    ..Default::default()
                }),
                rules: ctx.rules.snapshot(),
            };
            assert!(
                policy.permits_named_reply(&session, &source, upstream_ip, false),
                "non-QUIC UDP:443 reply must pass under ({udp_policy:?}, {quic_policy:?})"
            );
            assert!(
                !policy.permits_named_reply(&session, &source, upstream_ip, true),
                "QUIC UDP:443 reply must stay blocked under ({udp_policy:?}, {quic_policy:?})"
            );
            assert!(
                !policy.permits_eif_reply(&session, &source, upstream_ip),
                "unsolicited EIF UDP:443 reply remains blocked"
            );
        }
    }

    #[test]
    fn chain_loop_check_blocks_exit_hop_loop_in_select_and_revalidate() {
        let listener: SocketAddr = "127.0.0.1:17891".parse().unwrap();
        let ctx = crate::transparent::tests::ctx(RuleAction::Proxy("ch".into()));
        let entry = udp_node("hop1", "203.0.113.10", 1080);
        let safe_exit = udp_node("hop2", "203.0.113.20", 1080);
        let chain = ProxyChain {
            id: "ch".into(),
            name: "ch".into(),
            hops: vec!["hop1".into(), "hop2".into()],
            notes: String::new(),
            latency_ms: None,
            healthy: true,
        };
        ctx.rules.hot_reload_with_chains(
            Tables {
                rules: Vec::new(),
                proxies: vec![entry.clone(), safe_exit.clone()],
                groups: Vec::new(),
                chains: vec![chain.clone()],
            },
            RuleAction::Proxy("ch".into()),
            DefaultRulePolicy::default(),
        );
        let session = make_session(Arc::clone(&ctx), listener);
        let policy = Policy::load(&ctx);

        // 1. Target matching exit hop (203.0.113.20:1080) must be blocked in Route::select.
        let loop_target = Target {
            host: "203.0.113.20".into(),
            port: 1080,
        };
        let packet_to_exit = Datagram {
            target: loop_target.clone(),
            payload: b"ping",
        };
        assert!(Route::select(&session, &policy, &packet_to_exit, None).is_none());

        // 2. Normal target succeeds initially, then fails revalidation if exit hop
        //    later points to our own listener.
        let normal_target = Target {
            host: "198.51.100.5".into(),
            port: 5353,
        };
        let normal_packet = Datagram {
            target: normal_target.clone(),
            payload: b"ping",
        };
        let selected = Route::select(&session, &policy, &normal_packet, None).unwrap();
        assert!(policy.revalidate_flow(
            &session,
            &normal_target,
            None,
            Some("203.0.113.10".parse().unwrap()),
            &selected.fingerprint,
        ));

        // Register the exit hop's address as a local listener (keeping the same
        // route_endpoint_sig) so revalidate_flow specifically hits route_loop_check
        // on the exit hop, and Route::select also rejects it.
        ctx.loop_guard
            .register_listener("203.0.113.20:1080".parse().unwrap());
        assert!(Route::select(&session, &policy, &normal_packet, None).is_none());
        assert!(!policy.revalidate_flow(
            &session,
            &normal_target,
            None,
            Some("203.0.113.10".parse().unwrap()),
            &selected.fingerprint,
        ));
        ctx.loop_guard
            .unregister_listener("203.0.113.20:1080".parse().unwrap());

        // Also verify a reloaded chain whose exit hop matches session.listener is blocked.
        let listener_exit = udp_node("hop2", "127.0.0.1", listener.port());
        ctx.rules.hot_reload_with_chains(
            Tables {
                rules: Vec::new(),
                proxies: vec![entry, listener_exit],
                groups: Vec::new(),
                chains: vec![chain],
            },
            RuleAction::Proxy("ch".into()),
            DefaultRulePolicy::default(),
        );
        let reloaded = Policy::load(&ctx);
        assert!(Route::select(&session, &reloaded, &normal_packet, None).is_none());
    }
}
