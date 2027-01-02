//! UDP sessions for redirect engines: one upstream socket per app endpoint and
//! original destination, with replies sent back through an engine-specific path.

use super::{Intercepted, Relay};
use crate::sniff;
use crate::tun::stack::{
    build_record_for_target, looks_like_quic_packet, preview_flow_target,
    udp_policy_block_reason_for_payload,
};
use crate::tun::upstream::{self, UdpReply};
use crate::EngineContext;
use parking_lot::Mutex;
use proxyfilter_core::{
    is_multicast_or_link_local, AdvancedProtectionConfig, CompiledRuleSnapshot, DnsAndLeakConfig,
    FlowQuery, Ipv6LeakPolicy, MatchOutcome, MemLogCategory, MemLogLevel, NicMissingPolicy,
    ProxyGroup, ProxyGroupStrategy, ProxyProtocol, RuleAction, RuleSource, ShadowsocksCipher,
    TelemetryStore, TransportProtocol, UpstreamRoute,
};
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::io;
use std::net::SocketAddr;
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

/// Hard ceiling on UDP sessions per redirect engine; the configured flow
/// limit usually applies first.
pub(crate) const MAX_UDP_SESSIONS: usize = 65_536;
/// Datagrams kept while the sending app is being identified.
const PENDING_DATAGRAMS: usize = 32;
/// Per-session upload and reply channel capacity to absorb game/WebRTC bursts.
const SESSION_CHANNEL_CAP: usize = 256;
/// How long a refused flow stays refused before it is looked at again, so a
/// blocked stream is not re-identified for every datagram.
const REFUSED_FOR: Duration = Duration::from_secs(10);
/// Minimum interval between periodic sweeps of closed or expired session slots.
const SWEEP_INTERVAL: Duration = Duration::from_secs(15);

/// Snapshot pointers and rule version observed during the last policy sync.
struct PolicyStamp {
    ctx: Weak<EngineContext>,
    rules_version: u64,
    rules_ptr: usize,
    protection: Arc<AdvancedProtectionConfig>,
    dns: Arc<DnsAndLeakConfig>,
    telemetry: Weak<TelemetryStore>,
}

impl PolicyStamp {
    fn capture(
        ctx: &Arc<EngineContext>,
        rules: &Arc<CompiledRuleSnapshot>,
        protection: &Arc<AdvancedProtectionConfig>,
        dns: &Arc<DnsAndLeakConfig>,
    ) -> Self {
        Self {
            ctx: Arc::downgrade(ctx),
            rules_version: rules.version,
            rules_ptr: Arc::as_ptr(rules) as usize,
            protection: Arc::clone(protection),
            dns: Arc::clone(dns),
            telemetry: Arc::downgrade(&ctx.telemetry),
        }
    }

    fn matches(
        &self,
        ctx: &Arc<EngineContext>,
        rules: &Arc<CompiledRuleSnapshot>,
        protection: &Arc<AdvancedProtectionConfig>,
        dns: &Arc<DnsAndLeakConfig>,
    ) -> bool {
        self.same_ctx(ctx)
            && self.rules_version == rules.version
            && self.rules_ptr == Arc::as_ptr(rules) as usize
            && Arc::ptr_eq(&self.protection, protection)
            && Arc::ptr_eq(&self.dns, dns)
    }

    fn same_ctx(&self, ctx: &Arc<EngineContext>) -> bool {
        self.ctx.upgrade().is_some_and(|old| Arc::ptr_eq(&old, ctx))
    }

    fn same_telemetry(&self, ctx: &Arc<EngineContext>) -> bool {
        self.telemetry
            .upgrade()
            .is_some_and(|old| Arc::ptr_eq(&old, &ctx.telemetry))
    }
}

/// Credential-safe signature of one proxy hop's transport endpoint.
#[derive(Clone, PartialEq, Eq)]
struct HopEndpointSig {
    id: String,
    protocol: ProxyProtocol,
    host: String,
    port: u16,
    creds_hash: u64,
    cipher: Option<ShadowsocksCipher>,
    tls_skip_verify: bool,
    supports_udp: bool,
    bind_nic_id: Option<String>,
    dns: Vec<String>,
}

fn credentials_hash(username: Option<&str>, password: Option<&str>) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    username.hash(&mut hasher);
    password.hash(&mut hasher);
    hasher.finish()
}

fn route_endpoint_sig(route: &UpstreamRoute) -> Vec<HopEndpointSig> {
    route
        .via
        .iter()
        .chain(std::iter::once(&route.exit))
        .map(|node| HopEndpointSig {
            id: node.id.clone(),
            protocol: node.protocol,
            host: node.host.clone(),
            port: node.port,
            creds_hash: credentials_hash(node.username.as_deref(), node.password.as_deref()),
            cipher: node.cipher,
            tls_skip_verify: node.tls_skip_verify,
            supports_udp: node.supports_udp,
            bind_nic_id: node.bind_nic_id.clone(),
            dns: node.dns.clone(),
        })
        .collect()
}

/// Effective routing decision for one transparent UDP flow, used to keep
/// unaffected sessions alive across policy and health reloads.
#[derive(Clone, PartialEq, Eq)]
struct TransparentUdpFingerprint {
    action: RuleAction,
    lb_group_id: Option<String>,
    nic: Option<String>,
    nic_missing_policy: NicMissingPolicy,
    named_domain: Option<String>,
    node_sig: Option<Vec<HopEndpointSig>>,
    ipv6_v4_guard: bool,
    blocked: bool,
}

/// An established UDP relay paired with flow metadata and its route fingerprint.
#[derive(Clone)]
struct OpenSession {
    tx: mpsc::Sender<Vec<u8>>,
    flow: Intercepted,
    announced: Option<String>,
    is_quic: bool,
    fingerprint: TransparentUdpFingerprint,
    policy_gen: u64,
}

/// A session being opened off the receive loop.
struct Pending {
    buffered: Vec<Vec<u8>>,
    /// `None` while undecided; `Some(None)` when refused.
    outcome: Option<Option<OpenSession>>,
    since: Instant,
}

enum Slot {
    Open(Box<OpenSession>),
    Pending(Arc<Mutex<Pending>>),
}

impl Slot {
    fn alive(&self) -> bool {
        match self {
            Self::Open(session) => !session.tx.is_closed(),
            Self::Pending(p) => {
                let p = p.lock();
                match &p.outcome {
                    None => true,
                    Some(Some(session)) => !session.tx.is_closed(),
                    Some(None) => p.since.elapsed() < REFUSED_FOR,
                }
            }
        }
    }
}

/// Opens the way back from an original destination to the app.
pub(crate) trait ReturnPath: Send + Sync + 'static {
    /// A sink that delivers datagrams to `flow.src` so the app sees them come
    /// from `flow.dst`.
    fn open(&self, flow: &Intercepted) -> io::Result<Box<dyn ReturnSink>>;
}

/// Sends reply payloads for one session. Must not block; a full buffer drops
/// the datagram, as the network would.
pub(crate) trait ReturnSink: Send + 'static {
    fn send(&mut self, payload: &[u8]) -> io::Result<()>;
}

/// Session table owned by one receive loop.
pub(crate) struct UdpHub {
    relay: Relay,
    path: Arc<dyn ReturnPath>,
    sessions: HashMap<(SocketAddr, SocketAddr, Option<String>), Slot>,
    limit: usize,
    policy: Option<PolicyStamp>,
    policy_gen: u64,
    last_sweep: Instant,
    sweep_interval: Duration,
}

impl UdpHub {
    pub(crate) fn new(relay: Relay, path: Arc<dyn ReturnPath>) -> Self {
        Self {
            relay,
            path,
            sessions: HashMap::new(),
            limit: MAX_UDP_SESSIONS,
            policy: None,
            policy_gen: 0,
            last_sweep: Instant::now(),
            sweep_interval: SWEEP_INTERVAL,
        }
    }

    /// Live sessions, for tests and diagnostics.
    #[allow(dead_code)]
    pub(crate) fn len(&self) -> usize {
        self.sessions.len()
    }

    /// Override the dead-session sweep interval in tests to avoid long waits.
    #[cfg(test)]
    pub(crate) fn set_sweep_interval(&mut self, interval: Duration) {
        self.sweep_interval = interval;
    }

    /// Re-verify live sessions when context, rules, protection, or DNS settings
    /// change: drop refused caches immediately and evict only sessions whose
    /// effective route fingerprint changed.
    fn refresh_policy(&mut self, ctx: &Arc<EngineContext>) {
        let rules = ctx.rules.snapshot();
        let protection = ctx.protection.load_full();
        let dns = ctx.dns_cfg.load_full();
        if self
            .policy
            .as_ref()
            .is_some_and(|stamp| stamp.matches(ctx, &rules, &protection, &dns))
        {
            return;
        }
        let (same_ctx, same_telemetry) = self.policy.as_ref().map_or((true, true), |stamp| {
            (stamp.same_ctx(ctx), stamp.same_telemetry(ctx))
        });
        self.policy = Some(PolicyStamp::capture(ctx, &rules, &protection, &dns));
        self.policy_gen = self.policy_gen.wrapping_add(1);
        if self.sessions.is_empty() {
            return;
        }
        if !same_telemetry {
            self.sessions.clear();
            return;
        }
        let policy_gen = self.policy_gen;
        self.sessions.retain(|_, slot| match slot {
            Slot::Open(session) => {
                if session.tx.is_closed() {
                    return false;
                }
                if fingerprint_still_valid(ctx, &rules, &protection, &dns, session) {
                    session.policy_gen = policy_gen;
                    true
                } else {
                    false
                }
            }
            Slot::Pending(pending) => {
                let mut guard = pending.lock();
                match &mut guard.outcome {
                    // Always clear refused entries so newly permitted flows take effect at once.
                    Some(None) => false,
                    // Keep undecided async lookups only while on the same EngineContext.
                    None => same_ctx,
                    Some(Some(session)) => {
                        if session.tx.is_closed() {
                            return false;
                        }
                        if fingerprint_still_valid(ctx, &rules, &protection, &dns, session) {
                            session.policy_gen = policy_gen;
                            true
                        } else {
                            false
                        }
                    }
                }
            }
        });
    }

    /// Forward one datagram from the app, opening a session on first use.
    /// Identifying the app runs on the lookup thread; the receive loop never
    /// waits for it.
    pub(crate) fn dispatch(
        &mut self,
        ctx: &Arc<EngineContext>,
        flow: Intercepted,
        payload: Vec<u8>,
        rt: &tokio::runtime::Handle,
    ) {
        self.refresh_policy(ctx);
        if !self.sessions.is_empty() && self.last_sweep.elapsed() >= self.sweep_interval {
            self.sessions.retain(|_, slot| slot.alive());
            self.last_sweep = Instant::now();
        }
        let domain_key = flow
            .dst
            .ip()
            .is_unspecified()
            .then(|| flow.domain.as_deref().map(str::to_ascii_lowercase))
            .flatten();
        let key = (flow.src, flow.dst, domain_key);
        let payload = match self.forward(ctx, key.clone(), payload) {
            Some(payload) => payload,
            None => return,
        };
        let limit = self.limit.min(crate::limits::flow_limit(ctx));
        if self.sessions.len() >= limit {
            self.sessions.retain(|_, slot| slot.alive());
            self.last_sweep = Instant::now();
            if self.sessions.len() >= limit {
                crate::limits::note_limit_reached(ctx, self.relay.mode.short_name(), limit);
                return;
            }
        }
        let (relay, path) = (self.relay, Arc::clone(&self.path));
        let policy_gen = self.policy_gen;
        // An engine that already knows the app decides at once, unless the
        // rules need a host name that this datagram only begins to spell.
        let incomplete = || {
            relay.wants_host(ctx, &flow, TransportProtocol::Udp)
                && sniff::quic_host(std::slice::from_ref(&payload)) == sniff::Found::More
        };
        if flow.owner.is_some() && !incomplete() {
            let session = open_session(relay, &path, ctx, flow, vec![payload], policy_gen, rt);
            self.sessions.insert(
                key,
                match session {
                    Some(session) => Slot::Open(Box::new(session)),
                    None => refused(),
                },
            );
            return;
        }
        let pending = Arc::new(Mutex::new(Pending {
            buffered: vec![payload],
            outcome: None,
            since: Instant::now(),
        }));
        self.sessions
            .insert(key, Slot::Pending(Arc::clone(&pending)));
        let (ctx, handle) = (Arc::clone(ctx), rt.clone());
        rt.spawn(async move {
            let mut flow = flow;
            if flow.owner.is_none() {
                flow.owner =
                    crate::process::resolver::resolve((TransportProtocol::Udp, flow.src, flow.dst))
                        .await;
            }
            wait_for_hello(relay, &ctx, &flow, &pending).await;
            let mut guard = pending.lock();
            if Arc::strong_count(&pending) <= 1 {
                // Evicted by a policy reload or cap cleanup while owner lookup ran.
                return;
            }
            let buffered = std::mem::take(&mut guard.buffered);
            guard.outcome = Some(open_session(
                relay, &path, &ctx, flow, buffered, policy_gen, &handle,
            ));
            guard.since = Instant::now();
        });
    }

    /// Deliver to an existing session. Returns the payload when a new session
    /// has to be opened for it.
    fn forward(
        &mut self,
        ctx: &Arc<EngineContext>,
        key: (SocketAddr, SocketAddr, Option<String>),
        payload: Vec<u8>,
    ) -> Option<Vec<u8>> {
        let Some(slot) = self.sessions.get(&key) else {
            return Some(payload);
        };
        let tx = match slot {
            Slot::Open(session) => session.tx.clone(),
            Slot::Pending(pending) => {
                let mut p = pending.lock();
                match &p.outcome {
                    None => {
                        if p.buffered.len() < PENDING_DATAGRAMS {
                            p.buffered.push(payload);
                        }
                        return None;
                    }
                    Some(None) if p.since.elapsed() < REFUSED_FOR => return None,
                    Some(None) => {
                        drop(p);
                        self.sessions.remove(&key);
                        return Some(payload);
                    }
                    Some(Some(session)) => {
                        let mut session = session.clone();
                        drop(p);
                        if session.tx.is_closed() {
                            self.sessions.remove(&key);
                            return Some(payload);
                        }
                        if session.policy_gen != self.policy_gen {
                            let rules = ctx.rules.snapshot();
                            let protection = ctx.protection.load_full();
                            let dns = ctx.dns_cfg.load_full();
                            if !fingerprint_still_valid(ctx, &rules, &protection, &dns, &session) {
                                self.sessions.remove(&key);
                                return Some(payload);
                            }
                            session.policy_gen = self.policy_gen;
                        }
                        let tx = session.tx.clone();
                        self.sessions
                            .insert(key.clone(), Slot::Open(Box::new(session)));
                        tx
                    }
                }
            }
        };
        match tx.try_send(payload) {
            Ok(()) | Err(mpsc::error::TrySendError::Full(_)) => None,
            Err(mpsc::error::TrySendError::Closed(payload)) => {
                self.sessions.remove(&key);
                Some(payload)
            }
        }
    }
}

/// A QUIC ClientHello may need two datagrams. Give the second one a moment to
/// arrive when a rule may hinge on the host name inside.
async fn wait_for_hello(
    relay: Relay,
    ctx: &EngineContext,
    flow: &Intercepted,
    pending: &Mutex<Pending>,
) {
    if !relay.wants_host(ctx, flow, TransportProtocol::Udp) {
        return;
    }
    let deadline = Instant::now() + sniff::QUIC_WAIT;
    while sniff::quic_host(&pending.lock().buffered) == sniff::Found::More
        && Instant::now() < deadline
    {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

fn refused() -> Slot {
    Slot::Pending(Arc::new(Mutex::new(Pending {
        buffered: Vec::new(),
        outcome: Some(None),
        since: Instant::now(),
    })))
}

fn ipv6_guard_active(
    protection: &AdvancedProtectionConfig,
    dns: &DnsAndLeakConfig,
    flow: &Intercepted,
    proxied: bool,
    named: bool,
) -> bool {
    proxied
        && !named
        && flow.domain.is_none()
        && flow.dst.ip().to_canonical().is_ipv6()
        && protection.dns_ip_leak_protection
        && dns.ipv6_policy == Ipv6LeakPolicy::BlockIpv6WhenProxyIsV4
}

/// Side-effect-free UDP decision preview mirroring `sniff::evaluate_named`.
fn preview_named_udp(
    ctx: &EngineContext,
    snapshot: &CompiledRuleSnapshot,
    dns: &DnsAndLeakConfig,
    app: sniff::App<'_>,
    host: Option<&str>,
    dst: SocketAddr,
) -> (MatchOutcome, bool) {
    let mut outcome = preview_flow_target(
        dns,
        snapshot,
        &ctx.loop_guard,
        app,
        host,
        dst,
        TransportProtocol::Udp,
    );
    if outcome.action == RuleAction::Block {
        let (_, process_name, process_path) = app;
        let query = FlowQuery {
            process_name,
            process_path,
            dst_domain: host,
            dst_ip: (!dst.ip().is_unspecified()).then(|| dst.ip().to_canonical()),
            dst_port: dst.port(),
            protocol: TransportProtocol::Udp,
        };
        outcome = snapshot.dns_over_tcp(&query).unwrap_or(outcome);
    }
    let by_name = host.is_some()
        && preview_flow_target(
            dns,
            snapshot,
            &ctx.loop_guard,
            app,
            None,
            dst,
            TransportProtocol::Udp,
        )
        .rule_id
            != outcome.rule_id;
    (outcome, by_name)
}

fn stored_udp_action<'a>(
    snapshot: &'a CompiledRuleSnapshot,
    outcome: &MatchOutcome,
) -> Option<&'a RuleAction> {
    match outcome.rule_source {
        RuleSource::User => snapshot
            .rules()
            .iter()
            .find(|rule| rule.id == outcome.rule_id)
            .map(|rule| rule.udp_action.as_ref().unwrap_or(&rule.action)),
        RuleSource::Default if outcome.rule_id == "default" => Some(snapshot.fallback_action()),
        _ => None,
    }
}

fn rule_via_nic<'a>(snapshot: &'a CompiledRuleSnapshot, outcome: &MatchOutcome) -> Option<&'a str> {
    if outcome.rule_source != RuleSource::User {
        return None;
    }
    snapshot
        .rules()
        .iter()
        .find(|rule| rule.id == outcome.rule_id)
        .and_then(|rule| rule.via_nic_for(TransportProtocol::Udp))
}

fn group_contains_member(
    snapshot: &CompiledRuleSnapshot,
    group: &ProxyGroup,
    target_node_id: &str,
    depth: usize,
) -> bool {
    if depth >= 8 {
        return false;
    }
    group.members.iter().any(|member| {
        member == target_node_id
            || snapshot.lookup_group(member).is_some_and(|nested| {
                group_contains_member(snapshot, &nested, target_node_id, depth + 1)
            })
    })
}

fn find_lb_group_for_node(
    snapshot: &CompiledRuleSnapshot,
    target_id: &str,
    bound_node_id: &str,
    depth: usize,
) -> Option<String> {
    if depth >= 8 {
        return None;
    }
    let group = snapshot.lookup_group(target_id)?;
    if matches!(
        group.strategy,
        ProxyGroupStrategy::LoadBalance | ProxyGroupStrategy::Random
    ) {
        return group_contains_member(snapshot, &group, bound_node_id, depth).then_some(group.id);
    }
    for member in &group.members {
        if let Some(found) = find_lb_group_for_node(snapshot, member, bound_node_id, depth + 1) {
            return Some(found);
        }
    }
    None
}

fn resolve_lb_group_id(
    snapshot: &CompiledRuleSnapshot,
    outcome: &MatchOutcome,
    bound_node_id: &str,
) -> Option<String> {
    let RuleAction::Proxy(target_id) = stored_udp_action(snapshot, outcome)? else {
        return None;
    };
    find_lb_group_for_node(snapshot, target_id, bound_node_id, 0)
}

struct GroupCandidate {
    node_id: String,
    route: UpstreamRoute,
    via_nic: Option<String>,
    healthy: bool,
    latency_ms: Option<u32>,
}

fn route_carries_tcp(route: &UpstreamRoute) -> bool {
    route
        .via
        .iter()
        .chain(std::iter::once(&route.exit))
        .all(|node| node.protocol.supports_mixed_tcp() && node.auth_issue().is_none())
}

fn collect_group_candidates(
    snapshot: &CompiledRuleSnapshot,
    group: &ProxyGroup,
    tcp_fallback: bool,
    depth: usize,
    out: &mut Vec<GroupCandidate>,
) {
    if depth >= 8 {
        return;
    }
    for member_id in &group.members {
        let proto = if tcp_fallback {
            TransportProtocol::Tcp
        } else {
            TransportProtocol::Udp
        };
        if let Some(route) = snapshot.lookup_route_for(member_id, proto) {
            let compatible = if tcp_fallback {
                route_carries_tcp(&route)
            } else {
                route.carries_udp()
            };
            if compatible {
                let via_nic = group
                    .bind_nic_id
                    .clone()
                    .or_else(|| route.entry().bind_nic_id.clone());
                // A chain is judged by its own probe, not by its exit node's.
                let (healthy, latency_ms) = snapshot
                    .chain_observation(member_id)
                    .unwrap_or((route.exit.healthy, route.exit.latency_ms));
                out.push(GroupCandidate {
                    node_id: member_id.clone(),
                    route,
                    via_nic,
                    healthy,
                    latency_ms,
                });
            }
        } else if let Some(nested) = snapshot.lookup_group(member_id) {
            let start = out.len();
            collect_group_candidates(snapshot, &nested, tcp_fallback, depth + 1, out);
            if let Some(group_nic) = group.bind_nic_id.as_ref() {
                for cand in &mut out[start..] {
                    cand.via_nic = Some(group_nic.clone());
                }
            }
        }
    }
}

/// Check whether `bound_node_id` remains an eligible member of a `LoadBalance`
/// or `Random` group under `snapshot`, returning its current route and NIC.
fn lb_group_member_still_eligible(
    snapshot: &CompiledRuleSnapshot,
    group_id: &str,
    bound_node_id: &str,
    dst_port: u16,
    rule_nic: Option<&str>,
) -> Option<(UpstreamRoute, Option<String>)> {
    let group = snapshot.lookup_group(group_id)?;
    if !matches!(
        group.strategy,
        ProxyGroupStrategy::LoadBalance | ProxyGroupStrategy::Random
    ) {
        return None;
    }
    let mut candidates = Vec::new();
    collect_group_candidates(snapshot, &group, false, 0, &mut candidates);
    if candidates.is_empty() && dst_port == 53 {
        collect_group_candidates(snapshot, &group, true, 0, &mut candidates);
    }
    if candidates.is_empty() {
        return None;
    }
    let any_healthy = candidates.iter().any(|c| c.healthy);
    let any_unprobed = candidates.iter().any(|c| c.latency_ms.is_none());
    let eligible = candidates.into_iter().find(|c| {
        if c.node_id != bound_node_id {
            return false;
        }
        if any_healthy {
            c.healthy
        } else if any_unprobed {
            c.latency_ms.is_none()
        } else {
            true
        }
    })?;
    let effective_nic = rule_nic
        .map(str::to_owned)
        .or(eligible.via_nic)
        .or_else(|| eligible.route.entry().bind_nic_id.clone());
    Some((eligible.route, effective_nic))
}

#[allow(clippy::too_many_arguments)]
fn compute_fingerprint(
    snapshot: &CompiledRuleSnapshot,
    protection: &AdvancedProtectionConfig,
    dns: &DnsAndLeakConfig,
    flow: &Intercepted,
    announced: Option<&str>,
    outcome: &MatchOutcome,
    by_name: bool,
    is_quic: Option<bool>,
) -> TransparentUdpFingerprint {
    let proxied = matches!(outcome.action, RuleAction::Proxy(_));
    let node = match &outcome.action {
        RuleAction::Proxy(id) => snapshot.lookup_route_for(id, TransportProtocol::Udp),
        _ => None,
    };
    let nic = match &outcome.action {
        RuleAction::DirectNic(id) => Some(id.clone()),
        _ => outcome
            .via_nic
            .clone()
            .or_else(|| node.as_ref().and_then(|n| n.entry().bind_nic_id.clone())),
    };
    let missing_proxy = proxied && node.is_none();
    let not_unicast = dns.bypass_lan_multicast
        && !flow.dst.ip().is_unspecified()
        && (is_multicast_or_link_local(flow.dst.ip())
            || crate::tun::broadcast::is_local_broadcast(flow.dst.ip()));
    let unsupported_udp =
        proxied && flow.dst.port() != 53 && !node.as_ref().is_some_and(UpstreamRoute::carries_udp);
    let policy_blocked = outcome.rule_source != RuleSource::LoopGuard
        && udp_policy_block_reason_for_payload(protection, dns, flow.dst.port(), proxied, is_quic)
            .is_some();
    let blocked = missing_proxy
        || not_unicast
        || unsupported_udp
        || policy_blocked
        || matches!(
            outcome.action,
            RuleAction::Block | RuleAction::AdaptiveGroup { .. }
        );
    let lb_group_id = match &outcome.action {
        RuleAction::Proxy(id) => resolve_lb_group_id(snapshot, outcome, id),
        _ => None,
    };
    let named = by_name && flow.domain.is_none() && proxied;
    let named_domain = flow
        .domain
        .clone()
        .or_else(|| announced.filter(|_| named).map(str::to_owned));
    TransparentUdpFingerprint {
        action: outcome.action.clone(),
        lb_group_id,
        nic,
        nic_missing_policy: outcome.nic_missing_policy,
        named_domain,
        node_sig: node.as_ref().map(route_endpoint_sig),
        ipv6_v4_guard: ipv6_guard_active(protection, dns, flow, proxied, named),
        blocked,
    }
}

/// Re-evaluate an established session without side effects and return `true`
/// when its effective route, endpoint, and UDP/QUIC policies are unchanged.
fn fingerprint_still_valid(
    ctx: &EngineContext,
    snapshot: &CompiledRuleSnapshot,
    protection: &AdvancedProtectionConfig,
    dns: &DnsAndLeakConfig,
    session: &OpenSession,
) -> bool {
    let app = sniff::app_of(session.flow.owner.as_ref());
    let shown_host = session
        .flow
        .domain
        .as_deref()
        .or(session.announced.as_deref());
    let (outcome, by_name) =
        preview_named_udp(ctx, snapshot, dns, app, shown_host, session.flow.dst);
    let preview_fp = compute_fingerprint(
        snapshot,
        protection,
        dns,
        &session.flow,
        session.announced.as_deref(),
        &outcome,
        by_name,
        Some(session.is_quic),
    );
    if preview_fp.blocked {
        return false;
    }
    // LoadBalance/Random preview always returns member 0; keep a session bound
    // to another member as long as that member stays healthy and unchanged.
    if let (Some(group_id), RuleAction::Proxy(bound_id)) = (
        session.fingerprint.lb_group_id.as_deref(),
        &session.fingerprint.action,
    ) {
        if preview_fp.lb_group_id.as_deref() == Some(group_id) {
            let Some((route, effective_nic)) = lb_group_member_still_eligible(
                snapshot,
                group_id,
                bound_id,
                session.flow.dst.port(),
                rule_via_nic(snapshot, &outcome),
            ) else {
                return false;
            };
            let named = by_name && session.flow.domain.is_none();
            let named_domain = session
                .flow
                .domain
                .clone()
                .or_else(|| session.announced.as_ref().filter(|_| named).cloned());
            return session.fingerprint.node_sig.as_deref() == Some(&route_endpoint_sig(&route))
                && session.fingerprint.nic == effective_nic
                && session.fingerprint.nic_missing_policy == outcome.nic_missing_policy
                && session.fingerprint.named_domain == named_domain
                && session.fingerprint.ipv6_v4_guard
                    == ipv6_guard_active(protection, dns, &session.flow, true, named)
                && !session.fingerprint.blocked;
        }
    }
    preview_fp == session.fingerprint
}

fn log_udp_policy_rejection(
    relay: Relay,
    ctx: &EngineContext,
    label: &str,
    flow: &Intercepted,
    shown_host: Option<&str>,
    reason: &str,
) {
    let shown_dst = match shown_host {
        Some(host) => format!("{host}:{}", flow.dst.port()),
        None => format!("{}:{}", flow.dst.ip(), flow.dst.port()),
    };
    ctx.telemetry.mem_logs().push(
        MemLogLevel::Warn,
        MemLogCategory::Bypass,
        label,
        format!(
            "{} UDP policy rejected ({reason}) -> {shown_dst}",
            relay.mode.short_name(),
        ),
    );
}

/// Decide one new flow and start its relay. `None` means it was refused and
/// already recorded; the datagrams are dropped, as the network would.
fn open_session(
    relay: Relay,
    path: &Arc<dyn ReturnPath>,
    ctx: &Arc<EngineContext>,
    flow: Intercepted,
    payloads: Vec<Vec<u8>>,
    policy_gen: u64,
    rt: &tokio::runtime::Handle,
) -> Option<OpenSession> {
    let snapshot = ctx.rules.snapshot();
    let protection = ctx.protection.load_full();
    let dns = ctx.dns_cfg.load_full();
    let announced = if relay.wants_host(ctx, &flow, TransportProtocol::Udp) {
        sniff::quic_host(&payloads).host()
    } else {
        None
    };
    let shown_host = flow.domain.as_deref().or(announced.as_deref());
    let (pid, name, path_str) = flow
        .owner
        .as_ref()
        .map(|p| (p.pid, p.name.as_str(), p.path.as_str()))
        .unwrap_or((0, "", ""));
    let label = if name.is_empty() {
        relay.unknown_name
    } else {
        name
    };

    // Pre-check UDP/QUIC policy before `relay.decide` opens a FlowGuard so
    // policy rejections are attributed to `RuleSource::UdpPolicy` with the exact
    // policy reason in both the connection record and diagnostic log.
    let (preview, _preview_by_name) = preview_named_udp(
        ctx,
        &snapshot,
        &dns,
        (pid, name, path_str),
        shown_host,
        flow.dst,
    );
    let preview_proxied = matches!(preview.action, RuleAction::Proxy(_));
    let preview_node = match &preview.action {
        RuleAction::Proxy(id) => snapshot.lookup_route_for(id, TransportProtocol::Udp),
        _ => None,
    };
    let preview_missing_proxy = preview_proxied && preview_node.is_none();
    let preview_not_unicast = dns.bypass_lan_multicast
        && !flow.dst.ip().is_unspecified()
        && (is_multicast_or_link_local(flow.dst.ip())
            || crate::tun::broadcast::is_local_broadcast(flow.dst.ip()));
    let preview_unsupported_udp = preview_proxied
        && flow.dst.port() != 53
        && !preview_node
            .as_ref()
            .is_some_and(UpstreamRoute::carries_udp);
    let preview_allowed_by_rules = !preview_missing_proxy
        && !preview_not_unicast
        && !preview_unsupported_udp
        && !matches!(
            preview.action,
            RuleAction::Block | RuleAction::AdaptiveGroup { .. }
        );
    let is_quic = payloads.first().is_some_and(|p| looks_like_quic_packet(p));
    if preview_allowed_by_rules && preview.rule_source != RuleSource::LoopGuard {
        if let Some(reason) = udp_policy_block_reason_for_payload(
            &protection,
            &dns,
            flow.dst.port(),
            preview_proxied,
            Some(is_quic),
        ) {
            let nic = match &preview.action {
                RuleAction::DirectNic(id) => Some(id.clone()),
                _ => preview.via_nic.clone().or_else(|| {
                    preview_node
                        .as_ref()
                        .and_then(|n| n.entry().bind_nic_id.clone())
                }),
            };
            let mut record = build_record_for_target(
                relay.mode,
                relay.unknown_name,
                pid,
                name,
                path_str,
                TransportProtocol::Udp,
                flow.src,
                shown_host,
                flow.dst,
                &preview,
                nic.as_deref(),
            );
            if flow.domain.is_none() {
                record.dst_ip = Some(flow.dst.ip());
                record.is_ipv6 = flow.dst.is_ipv6();
            }
            record.rule_source = RuleSource::UdpPolicy;
            record.rule_name = reason.to_owned();
            record.action_label = RuleAction::Block.summary();
            ctx.telemetry
                .begin_flow(
                    record,
                    preview.eval_ns,
                    &RuleAction::Block,
                    protection.handle_direct_connections,
                )
                .block();
            log_udp_policy_rejection(relay, ctx, label, &flow, shown_host, reason);
            return None;
        }
    }

    let decision = relay.decide(ctx, &flow, announced.as_deref(), TransportProtocol::Udp)?;
    let req = decision.target;
    let proxied = matches!(req.action, RuleAction::Proxy(_));
    // A DNS question behind a node without UDP is asked over TCP by `run_udp`.
    if proxied
        && flow.dst.port() != 53
        && !req.node.as_ref().is_some_and(UpstreamRoute::carries_udp)
    {
        req.flow.block();
        let mode = relay.mode.short_name();
        let key = format!("udp-proxy-rejected:{mode}:{}", decision.label);
        ctx.telemetry.mem_logs().push_sampled_within(
            MemLogLevel::Warn,
            MemLogCategory::Bypass,
            key,
            &decision.label,
            format!(
                "{mode} UDP proxy rejected -> {} (requires SOCKS5/Shadowsocks UDP)",
                flow.dst
            ),
            crate::failure::BURST_LOG_WINDOW_MS,
        );
        return None;
    }
    let live_protection = ctx.protection.load_full();
    let live_dns = ctx.dns_cfg.load_full();
    if decision.source != RuleSource::LoopGuard {
        if let Some(reason) = udp_policy_block_reason_for_payload(
            &live_protection,
            &live_dns,
            flow.dst.port(),
            proxied,
            Some(is_quic),
        ) {
            req.flow.block();
            log_udp_policy_rejection(relay, ctx, &decision.label, &flow, shown_host, reason);
            return None;
        }
    }
    let mut sink = match path.open(&flow) {
        Ok(sink) => sink,
        Err(err) => {
            let reason = crate::failure::io_reason(err.kind());
            req.flow.fail_with(reason);
            let mode = relay.mode.short_name();
            let key = format!("udp-return-failed:{mode}:{}:{reason:?}", decision.label);
            ctx.telemetry.mem_logs().push_sampled_within(
                MemLogLevel::Error,
                MemLogCategory::Error,
                key,
                &decision.label,
                format!("{mode} UDP return path failed -> {}: {err}", flow.dst),
                crate::failure::BURST_LOG_WINDOW_MS,
            );
            return None;
        }
    };
    let lb_group_id = match &req.action {
        RuleAction::Proxy(id) => {
            let post_snapshot = ctx.rules.snapshot();
            if Arc::ptr_eq(&snapshot, &post_snapshot) {
                resolve_lb_group_id(&snapshot, &preview, id)
            } else {
                let (fresh, _) = preview_named_udp(
                    ctx,
                    &post_snapshot,
                    &live_dns,
                    (pid, name, path_str),
                    shown_host,
                    flow.dst,
                );
                resolve_lb_group_id(&post_snapshot, &fresh, id)
            }
        }
        _ => None,
    };
    let fingerprint = TransparentUdpFingerprint {
        action: req.action.clone(),
        lb_group_id,
        nic: req.nic.clone(),
        nic_missing_policy: req.nic_missing_policy,
        named_domain: req.domain.clone(),
        node_sig: req.node.as_ref().map(route_endpoint_sig),
        ipv6_v4_guard: ipv6_guard_active(&live_protection, &live_dns, &flow, proxied, req.named),
        blocked: false,
    };
    let idle = Duration::from_secs(live_dns.udp_session_timeout_secs.clamp(1, 86_400));
    let (tx, rx) = mpsc::channel::<Vec<u8>>(SESSION_CHANNEL_CAP);
    let (reply_tx, mut reply_rx) = mpsc::channel::<Vec<u8>>(SESSION_CHANNEL_CAP);
    for payload in payloads {
        let _ = tx.try_send(payload);
    }
    let reply_ctx = Arc::clone(ctx);
    let reply_mode = relay.mode.short_name();
    let reply_dst = flow.dst;
    let flow_src = flow.src;
    rt.spawn(upstream::run_udp(
        req,
        flow_src,
        idle,
        rx,
        UdpReply::Payload(reply_tx),
    ));
    rt.spawn(async move {
        let transient_target = format!("{reply_mode}-udp-reply-transient");
        let closed_target = format!("{reply_mode}-udp-reply-closed");
        while let Some(datagram) = reply_rx.recv().await {
            match sink.send(&datagram) {
                Ok(()) => {}
                Err(err) if err.kind() == io::ErrorKind::WouldBlock => {}
                Err(err) if crate::udp_socket::is_transient_udp_error(&err) => {
                    reply_ctx.telemetry.mem_logs().push_sampled(
                        MemLogLevel::Warn,
                        MemLogCategory::Error,
                        &transient_target,
                        format!(
                            "{reply_mode} UDP return path transient error -> {reply_dst}: {}",
                            err.kind()
                        ),
                    );
                }
                Err(err) => {
                    reply_ctx.telemetry.mem_logs().push_sampled(
                        MemLogLevel::Error,
                        MemLogCategory::Error,
                        &closed_target,
                        format!(
                            "{reply_mode} UDP return path closed -> {reply_dst}: {}",
                            err.kind()
                        ),
                    );
                    break;
                }
            }
        }
    });
    Some(OpenSession {
        tx,
        flow,
        announced,
        is_quic,
        fingerprint,
        policy_gen,
    })
}

#[cfg(test)]
mod group_tests {
    use super::lb_group_member_still_eligible;
    use proxyfilter_core::{
        DefaultRulePolicy, ProxyChain, ProxyGroup, ProxyGroupStrategy, ProxyNode, ProxyProtocol,
        RuleAction, RuleEngine, Tables,
    };

    #[test]
    fn a_chain_member_is_judged_by_its_own_probe() {
        let node = |port: u16| {
            crate::udp_chain::tests::node(([127, 0, 0, 1], port).into(), ProxyProtocol::Socks5)
        };
        let proxies: Vec<ProxyNode> = vec![node(1), node(2), node(3)];
        let chain = |id: &str, entry: &str| ProxyChain {
            id: id.into(),
            name: id.into(),
            hops: vec![entry.into(), "n3".into()],
            ..Default::default()
        };
        let rules = RuleEngine::new_with_chains(
            Tables {
                rules: Vec::new(),
                proxies,
                groups: vec![ProxyGroup {
                    id: "g".into(),
                    name: "g".into(),
                    strategy: ProxyGroupStrategy::LoadBalance,
                    members: vec!["up".into(), "down".into()],
                    ..Default::default()
                }],
                chains: vec![chain("up", "n1"), chain("down", "n2")],
            },
            RuleAction::Proxy("g".into()),
            DefaultRulePolicy::default(),
        );
        assert!(rules.update_chain_observation("up", true, Some(20)));
        assert!(rules.update_chain_observation("down", false, Some(900)));
        // The shared exit node was never probed, which says nothing about either.
        let snapshot = rules.snapshot();
        let eligible = |id| lb_group_member_still_eligible(&snapshot, "g", id, 443, None);
        assert!(eligible("up").is_some());
        assert!(eligible("down").is_none());
    }
}
