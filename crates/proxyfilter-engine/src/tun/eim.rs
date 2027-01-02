//! Engine-agnostic Full-Cone NAT (EIM + EIF) UDP transport pool and per-flow
//! routing fingerprint revalidation.
//!
//! All outbound UDP flows sharing the same `(app_src, UdpOutboundKey)` reuse a
//! single upstream UDP socket (one SOCKS5 `UDP ASSOCIATE`, one Shadowsocks UDP
//! socket, or one unconnected Direct `UdpSocket`), enabling Endpoint-Independent
//! Mapping (EIM) and Endpoint-Independent Filtering (EIF) for peer-to-peer and
//! gaming protocols (STUN, ICE, RakNet/MCBE, WebRTC) without leaking across
//! different routing rules or bypassing `Block` policies.

use super::device::{OutboundGuard, Waker};
use super::stack::{
    build_frag_needed, build_record_for_target, build_udp_packet, dns_hijack_applies,
    looks_like_quic_packet, preview_flow_target, udp_policy_block_reason_for_payload,
    unspecified_peer,
};
use super::upstream::{
    bind_udp, canonical, dial_raw, direct_fake_candidate_allowed, direct_ip_allowed_for,
    ensure_ipv6_guard, ensure_no_upstream_loop, order_udp_hops, resolve_proxy_hops,
    serves_the_node_for, strip_brackets, tunnel_to_route, udp_open_tag, CONNECT_TIMEOUT,
};
use crate::mixed::udp::wire;
use crate::nic::resolve_interface;
use crate::sniff::NameProbe;
use crate::udp_chain::UdpChain;
use crate::upstream::{shadowsocks, socks5, Credentials};
use crate::{EngineContext, OutboundFiveTuple};
use anyhow::{bail, ensure, Context, Result};
use proxyfilter_core::telemetry::FlowGuard;
use proxyfilter_core::{
    is_multicast_or_link_local, AdvancedProtectionConfig, CompiledRuleSnapshot, DnsAndLeakConfig,
    EngineMode, FailureReason, FlowQuery, MatchOutcome, MemLogCategory, MemLogLevel,
    NicMissingPolicy, ProxyGroupStrategy, ProxyNode, ProxyProtocol, RuleAction, RuleSource,
    TransportProtocol, UpstreamRoute,
};
use std::collections::HashMap;
use std::future::poll_fn;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::task::Poll;
use std::time::{Duration, Instant};
use tokio::io::AsyncReadExt;
use tokio::net::{TcpStream, UdpSocket};
use tokio::sync::mpsc;

/// Outbound channel capacity per shared Full-Cone EIM transport.
pub(crate) const EIM_CHANNEL_CAPACITY: usize = 256;

/// Upper bound on tracked subflows and FakeIP reverse entries per local UDP
/// endpoint to keep memory strictly bounded under port scans.
pub(crate) const MAX_SUBFLOWS_PER_TRANSPORT: usize = 128;

/// Identifies a reusable upstream UDP transport channel for one local UDP port.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum UdpOutboundKey {
    /// Direct outbound UDP via the system default route.
    Direct,
    /// Direct outbound UDP pinned to an explicit network interface ID.
    DirectNic(String),
    /// Proxied outbound UDP through a concrete SOCKS5 or Shadowsocks node.
    Proxy {
        node_id: String,
        via_nic: Option<String>,
        /// Stable hash of the node's connection-defining parameters, excluding
        /// volatile probe metrics (`latency_ms`, `healthy`).
        endpoint_sig: u64,
    },
}

/// Compute a deterministic 64-bit signature of a proxy node's connection-defining
/// attributes without including volatile health/latency probe fields.
pub(crate) fn proxy_endpoint_signature(node: &ProxyNode) -> u64 {
    const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
    const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;

    let mut hash = FNV_OFFSET;
    let mut feed = |bytes: &[u8]| {
        for &b in bytes {
            hash ^= u64::from(b);
            hash = hash.wrapping_mul(FNV_PRIME);
        }
        // Domain separator between fields to prevent concatenation collisions.
        hash ^= 0xff;
        hash = hash.wrapping_mul(FNV_PRIME);
    };

    let proto_tag: u8 = match node.protocol {
        ProxyProtocol::Socks5 => 1,
        ProxyProtocol::Socks4a => 2,
        ProxyProtocol::Http => 3,
        ProxyProtocol::Https => 4,
        ProxyProtocol::Shadowsocks => 5,
        ProxyProtocol::L2tp => 6,
        ProxyProtocol::Pptp => 7,
    };
    feed(&[proto_tag]);
    feed(strip_brackets(&node.host).to_ascii_lowercase().as_bytes());
    feed(&node.port.to_be_bytes());
    match node.username.as_deref() {
        Some(u) => {
            feed(&[1]);
            feed(u.as_bytes());
        }
        None => feed(&[0]),
    }
    match node.password.as_deref() {
        Some(p) => {
            feed(&[1]);
            feed(p.as_bytes());
        }
        None => feed(&[0]),
    }
    match node.ipsec_psk.as_deref() {
        Some(k) => {
            feed(&[1]);
            feed(k.as_bytes());
        }
        None => feed(&[0]),
    }
    match node.cipher {
        Some(c) => {
            feed(&[1]);
            feed(c.name().as_bytes());
        }
        None => feed(&[0]),
    }
    feed(&[u8::from(node.supports_udp)]);
    match node.bind_nic_id.as_deref() {
        Some(nic) => {
            feed(&[1]);
            feed(nic.as_bytes());
        }
        None => feed(&[0]),
    }
    feed(&(node.dns.len() as u64).to_be_bytes());
    for entry in &node.dns {
        feed(entry.as_bytes());
    }
    hash
}

/// [`proxy_endpoint_signature`] over every hop, entry first, so a change to any
/// hop of a chain opens a new transport. A single node keeps its own signature.
fn route_endpoint_signature(route: &UpstreamRoute) -> u64 {
    route
        .via
        .iter()
        .fold(proxy_endpoint_signature(&route.exit), |sig, node| {
            sig.rotate_left(17) ^ proxy_endpoint_signature(node)
        })
}

/// One node or chain a group can pick, with what keepalive checks about it.
struct GroupMember {
    id: String,
    healthy: bool,
    latency_ms: Option<u32>,
    signature: u64,
    nic: Option<String>,
}

/// Effective routing fingerprint for a single logical UDP flow `(src, dst)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct UdpRouteFingerprint {
    /// Logical proxy group ID when the matched rule selects a `LoadBalance` or
    /// `Random` group, enabling sticky keepalive across unrelated hot reloads.
    pub(crate) stored_group_id: Option<String>,
    /// Concrete resolved routing action (`Direct`, `DirectNic`, `Proxy`, or `Block`).
    pub(crate) action: RuleAction,
    /// Effective egress NIC override.
    pub(crate) via_nic: Option<String>,
    /// Missing-NIC policy attached to the winning rule.
    pub(crate) nic_missing_policy: NicMissingPolicy,
    /// Shared Full-Cone outbound key, or `None` for blocked/hijacked/DNS-over-TCP flows.
    pub(crate) outbound_key: Option<UdpOutboundKey>,
    /// Restored FakeIP or sniffed domain participating in the routing decision.
    pub(crate) named_domain: Option<String>,
    /// Whether port-53 traffic is hijacked by the built-in DNS responder.
    pub(crate) dns_hijack: bool,
    /// Whether `udp_policy` or `quic_policy` rejects this flow.
    pub(crate) blocked_by_policy: bool,
}

fn find_sticky_group_id(snapshot: &CompiledRuleSnapshot, outcome: &MatchOutcome) -> Option<String> {
    let stored = match outcome.rule_source {
        RuleSource::User => snapshot
            .rules()
            .iter()
            .find(|r| r.id == outcome.rule_id)
            .map(|r| r.udp_action.as_ref().unwrap_or(&r.action)),
        RuleSource::Default if outcome.rule_id == "default" => Some(snapshot.default_action()),
        _ => None,
    }?;
    let RuleAction::Proxy(target_id) = stored else {
        return None;
    };
    find_sticky_group_recursive(snapshot, target_id, 0)
}

fn find_sticky_group_recursive(
    snapshot: &CompiledRuleSnapshot,
    target_id: &str,
    depth: usize,
) -> Option<String> {
    if depth >= 8 {
        return None;
    }
    let group = snapshot.lookup_group(target_id)?;
    match group.strategy {
        ProxyGroupStrategy::LoadBalance | ProxyGroupStrategy::Random => Some(group.id),
        ProxyGroupStrategy::Manual => {
            let next = group
                .selected_member
                .as_deref()
                .or_else(|| group.members.first().map(String::as_str))?;
            find_sticky_group_recursive(snapshot, next, depth + 1)
        }
        ProxyGroupStrategy::AutoFastest | ProxyGroupStrategy::Failover => None,
    }
}

fn node_compatible_for_proto(node: &ProxyNode, proto: TransportProtocol) -> bool {
    let needs_udp = matches!(proto, TransportProtocol::Udp | TransportProtocol::Quic);
    let proto_ok = if needs_udp {
        node.supports_udp && node.protocol.supports_mixed_udp()
    } else {
        node.protocol.supports_mixed_tcp()
    };
    proto_ok && node.auth_issue().is_none()
}

/// Collect the compatible nodes and chains reachable inside `group_id`.
fn collect_group_members(
    snapshot: &CompiledRuleSnapshot,
    group_id: &str,
    proto: TransportProtocol,
    depth: usize,
    out: &mut Vec<GroupMember>,
) {
    if depth >= 8 {
        return;
    }
    let Some(group) = snapshot.lookup_group(group_id) else {
        return;
    };
    for member_id in &group.members {
        if let Some(node) = snapshot.lookup_proxy(member_id) {
            if node_compatible_for_proto(&node, proto) {
                let nic = group
                    .bind_nic_id
                    .clone()
                    .or_else(|| node.bind_nic_id.clone());
                out.push(GroupMember {
                    signature: proxy_endpoint_signature(&node),
                    id: node.id,
                    healthy: node.healthy,
                    latency_ms: node.latency_ms,
                    nic,
                });
            }
        } else if snapshot.lookup_group(member_id).is_some() {
            let start = out.len();
            collect_group_members(snapshot, member_id, proto, depth + 1, out);
            if let Some(outer_nic) = group.bind_nic_id.as_ref() {
                for member in &mut out[start..] {
                    member.nic = Some(outer_nic.clone());
                }
            }
        } else if let Some(route) = snapshot
            .lookup_route_for(member_id, proto)
            .filter(UpstreamRoute::carries_udp)
        {
            let (healthy, latency_ms) = snapshot
                .chain_observation(member_id)
                .unwrap_or((true, None));
            let nic = group
                .bind_nic_id
                .clone()
                .or_else(|| route.entry().bind_nic_id.clone());
            out.push(GroupMember {
                id: member_id.clone(),
                healthy,
                latency_ms,
                signature: route_endpoint_signature(&route),
                nic,
            });
        }
    }
}

/// Build a [`UdpRouteFingerprint`] from an already-evaluated [`MatchOutcome`].
#[allow(clippy::too_many_arguments)]
pub(crate) fn fingerprint_from_outcome(
    snapshot: &CompiledRuleSnapshot,
    protection: &AdvancedProtectionConfig,
    dns: &DnsAndLeakConfig,
    outcome: &MatchOutcome,
    by_name: bool,
    domain: Option<&str>,
    announced: Option<&str>,
    dst: SocketAddr,
    is_dns_gateway: bool,
    dns_hijack: bool,
    is_quic: Option<bool>,
) -> UdpRouteFingerprint {
    let node = match &outcome.action {
        RuleAction::Proxy(id) => snapshot.lookup_route_for(id, TransportProtocol::Udp),
        _ => None,
    };
    let via_nic = match &outcome.action {
        RuleAction::DirectNic(id) => Some(id.clone()),
        _ => outcome
            .via_nic
            .clone()
            .or_else(|| node.as_ref().and_then(|n| n.entry().bind_nic_id.clone())),
    };
    let action_blocked = matches!(
        outcome.action,
        RuleAction::Block | RuleAction::AdaptiveGroup { .. }
    ) || (is_dns_gateway && !dns_hijack);
    let proxy_unusable = !dns_hijack
        && matches!(outcome.action, RuleAction::Proxy(_))
        && !node
            .as_ref()
            .is_some_and(|route| dst.port() == 53 || route.carries_udp());
    let blocked_by_policy = !dns_hijack
        && !action_blocked
        && !proxy_unusable
        && outcome.rule_source != RuleSource::LoopGuard
        && udp_policy_block_reason_for_payload(
            protection,
            dns,
            dst.port(),
            node.is_some(),
            is_quic,
        )
        .is_some();

    let outbound_key = if dns_hijack || action_blocked || proxy_unusable || blocked_by_policy {
        None
    } else {
        match &outcome.action {
            RuleAction::Direct => Some(UdpOutboundKey::Direct),
            RuleAction::DirectNic(id) => Some(UdpOutboundKey::DirectNic(id.clone())),
            RuleAction::Proxy(id) => {
                node.as_ref()
                    .filter(|route| route.carries_udp())
                    .map(|route| UdpOutboundKey::Proxy {
                        node_id: id.clone(),
                        via_nic: via_nic.clone(),
                        endpoint_sig: route_endpoint_signature(route),
                    })
            }
            _ => None,
        }
    };

    let named = by_name && domain.is_none() && matches!(outcome.action, RuleAction::Proxy(_));
    let named_domain = domain
        .map(str::to_owned)
        .or_else(|| announced.filter(|_| named).map(str::to_owned));

    UdpRouteFingerprint {
        stored_group_id: find_sticky_group_id(snapshot, outcome),
        action: if action_blocked || proxy_unusable {
            RuleAction::Block
        } else {
            outcome.action.clone()
        },
        via_nic,
        nic_missing_policy: outcome.nic_missing_policy,
        outbound_key,
        named_domain,
        dns_hijack,
        blocked_by_policy,
    }
}

/// Pure, side-effect-free computation of a UDP flow's effective routing
/// fingerprint using `preview_flow_target` (never bumps hit counters or
/// advances load-balance cursors).
#[allow(clippy::too_many_arguments)]
pub(crate) fn compute_udp_fingerprint(
    ctx: &EngineContext,
    snapshot: &CompiledRuleSnapshot,
    protection: &AdvancedProtectionConfig,
    dns: &DnsAndLeakConfig,
    owner: (u32, &str, &str),
    domain: Option<&str>,
    announced: Option<&str>,
    dst: SocketAddr,
    is_quic: Option<bool>,
) -> UdpRouteFingerprint {
    let dns_svc = crate::dns::current();
    let is_dns_gateway =
        dst.port() == 53 && dns_svc.as_ref().is_some_and(|s| s.is_gateway(dst.ip()));

    let live_domain = if is_dns_gateway {
        None
    } else {
        match crate::dns::restore(dns_svc.as_deref(), dst.ip()) {
            crate::dns::FakeLookup::Domain(d) => Some(d),
            crate::dns::FakeLookup::Unmapped => {
                return UdpRouteFingerprint {
                    stored_group_id: None,
                    action: RuleAction::Block,
                    via_nic: None,
                    nic_missing_policy: NicMissingPolicy::Block,
                    outbound_key: None,
                    named_domain: None,
                    dns_hijack: false,
                    blocked_by_policy: true,
                };
            }
            crate::dns::FakeLookup::NotFake => domain.map(str::to_owned),
        }
    };
    let domain_ref = live_domain.as_deref();
    let eval_dst = if domain_ref.is_some() {
        unspecified_peer(dst)
    } else {
        dst
    };
    let shown_host = domain_ref.or(announced);
    let mut outcome = preview_flow_target(
        dns,
        snapshot,
        &ctx.loop_guard,
        owner,
        shown_host,
        eval_dst,
        TransportProtocol::Udp,
    );
    if outcome.action == RuleAction::Block && dst.port() == 53 {
        let query = FlowQuery {
            process_name: owner.1,
            process_path: owner.2,
            dst_domain: shown_host,
            dst_ip: (!eval_dst.ip().is_unspecified()).then(|| eval_dst.ip().to_canonical()),
            dst_port: eval_dst.port(),
            protocol: TransportProtocol::Udp,
        };
        if let Some(dot) = snapshot.dns_over_tcp(&query) {
            outcome = dot;
        }
    }
    let by_name = shown_host.is_some()
        && preview_flow_target(
            dns,
            snapshot,
            &ctx.loop_guard,
            owner,
            None,
            eval_dst,
            TransportProtocol::Udp,
        )
        .rule_id
            != outcome.rule_id;
    let dns_hijack =
        dns_svc.is_some() && dns_hijack_applies(&outcome, dst.port(), is_dns_gateway, dns);

    fingerprint_from_outcome(
        snapshot,
        protection,
        dns,
        &outcome,
        by_name,
        domain_ref,
        announced,
        dst,
        is_dns_gateway,
        dns_hijack,
        is_quic,
    )
}

/// Return `true` if an existing UDP flow with fingerprint `old` remains valid
/// under the newly computed fingerprint `new` and `snapshot`, preserving sticky
/// node assignments inside `LoadBalance` / `Random` groups while still
/// invalidating on policy blocks, node endpoint changes, or unhealthy removal.
pub(crate) fn fingerprint_still_valid(
    old: &UdpRouteFingerprint,
    new: &UdpRouteFingerprint,
    snapshot: &CompiledRuleSnapshot,
    dst_proto: TransportProtocol,
) -> bool {
    if new.blocked_by_policy || old.blocked_by_policy != new.blocked_by_policy {
        return false;
    }
    if old.dns_hijack != new.dns_hijack
        || old.nic_missing_policy != new.nic_missing_policy
        || old.named_domain != new.named_domain
    {
        return false;
    }
    if old == new {
        return true;
    }
    // Sticky keepalive for LoadBalance / Random proxy groups: preview() always
    // shows index 0, so verify that the already-bound node is still an eligible,
    // unchanged member of the same group.
    let (Some(old_gid), Some(new_gid)) = (&old.stored_group_id, &new.stored_group_id) else {
        return false;
    };
    if old_gid != new_gid {
        return false;
    }
    let (
        RuleAction::Proxy(old_node_id),
        RuleAction::Proxy(_),
        Some(UdpOutboundKey::Proxy {
            node_id: old_key_node,
            via_nic: old_key_nic,
            endpoint_sig: old_sig,
        }),
    ) = (&old.action, &new.action, &old.outbound_key)
    else {
        return false;
    };
    if old_node_id != old_key_node {
        return false;
    }
    let mut members = Vec::new();
    collect_group_members(snapshot, old_gid, dst_proto, 0, &mut members);
    let Some(node) = members.iter().find(|m| m.id == *old_node_id) else {
        return false;
    };
    // Check health pool eligibility matching policy::resolve_target.
    let any_healthy = members.iter().any(|m| m.healthy);
    let any_unprobed = members.iter().any(|m| m.latency_ms.is_none());
    let eligible = if any_healthy {
        node.healthy
    } else if any_unprobed {
        node.latency_ms.is_none()
    } else {
        true
    };
    if !eligible {
        return false;
    }
    // Ensure the bound node's connection-defining parameters and effective NIC
    // did not change.
    if node.signature != *old_sig {
        return false;
    }
    // If the rule itself sets via_nic, `new.via_nic` carries it; otherwise the
    // group/node bind_nic applies. Accept when either matches `old_key_nic`.
    let effective_nic = if new.via_nic.is_some()
        && new.outbound_key.as_ref().is_some_and(|k| match k {
            UdpOutboundKey::Proxy {
                node_id: new_id,
                via_nic: new_nic,
                ..
            } => snapshot
                .lookup_route_for(new_id, dst_proto)
                .is_none_or(|route| route.entry().bind_nic_id != *new_nic),
            _ => false,
        }) {
        new.via_nic.as_ref()
    } else {
        node.nic.as_ref()
    };
    old_key_nic.as_ref() == effective_nic
}

/// Key identifying a single Full-Cone EIM upstream UDP transport.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct EimTransportKey {
    pub(crate) app_src: SocketAddr,
    pub(crate) outbound: UdpOutboundKey,
}

/// Liveness handle shared between outer UDP session tables and an EIM worker's
/// `SubflowEntry`. Dropping the worker-side guard automatically marks the
/// subflow dead so outer tables re-open instead of silently blackholing packets.
#[derive(Clone)]
pub(crate) struct SubflowAlive(Arc<AtomicBool>);

pub(crate) struct SubflowAliveGuard(Arc<AtomicBool>);

impl SubflowAlive {
    pub(crate) fn new() -> (Self, SubflowAliveGuard) {
        let flag = Arc::new(AtomicBool::new(true));
        (Self(Arc::clone(&flag)), SubflowAliveGuard(flag))
    }

    #[inline]
    pub(crate) fn is_alive(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }
}

impl Drop for SubflowAliveGuard {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

/// A single outbound datagram routed through a shared [`EimTransportHandle`].
pub(crate) struct EimOutboundPacket {
    pub(crate) orig_dst: SocketAddr,
    pub(crate) target_domain: Option<String>,
    pub(crate) named: bool,
    pub(crate) is_fake_ip: bool,
    pub(crate) payload: Vec<u8>,
    /// Provided when opening a new subflow; `None` on subsequent packets.
    pub(crate) flow: Option<FlowGuard>,
    /// Worker-owned liveness guard paired with `flow`; dropped on eviction or failure.
    pub(crate) alive: Option<SubflowAliveGuard>,
    pub(crate) effective_mtu: u16,
}

/// Control and data commands delivered to a running EIM transport task.
#[allow(dead_code)]
pub(crate) enum EimCommand {
    Send(EimOutboundPacket),
    DropFlow(SocketAddr),
}

/// Engine-agnostic inbound UDP datagram emitted by Full-Cone EIF receive loops.
#[allow(dead_code)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct EimDatagram {
    pub(crate) src: SocketAddr,
    pub(crate) dst: SocketAddr,
    pub(crate) payload: Vec<u8>,
}

/// Delivery sink for Full-Cone EIF replies and PMTUD ICMP PTB packets.
pub(crate) enum EimReplySink {
    /// Layer-3 TUN device sink producing complete IPv4/IPv6 UDP & ICMP packets.
    TunIp {
        tx: mpsc::Sender<Vec<u8>>,
        wake: Waker,
    },
    /// Engine-agnostic datagram sink (for WinDivert / NDIS / headless tests).
    #[allow(dead_code)]
    Datagram(mpsc::Sender<EimDatagram>),
}

impl EimReplySink {
    async fn send_udp(&self, from: SocketAddr, to: SocketAddr, payload: &[u8]) -> bool {
        match self {
            Self::TunIp { tx, wake } => {
                let Some(pkt) = build_udp_packet(from, to, payload) else {
                    tracing::warn!(
                        %from,
                        %to,
                        len = payload.len(),
                        "EIM failed to build UDP reply packet"
                    );
                    return true;
                };
                let ok = tx.send(pkt).await.is_ok();
                wake();
                ok
            }
            Self::Datagram(tx) => tx
                .send(EimDatagram {
                    src: from,
                    dst: to,
                    payload: payload.to_vec(),
                })
                .await
                .is_ok(),
        }
    }

    async fn send_icmp_ptb(
        &self,
        app_src: SocketAddr,
        orig_dst: SocketAddr,
        payload: &[u8],
        effective_mtu: u16,
    ) {
        if let Self::TunIp { tx, wake } = self {
            if let Some(orig_pkt) = build_udp_packet(app_src, orig_dst, payload) {
                if let Some(icmp) = build_frag_needed(app_src, orig_dst, &orig_pkt, effective_mtu) {
                    let _ = tx.send(icmp).await;
                    wake();
                }
            }
        }
    }
}

/// Configuration used to spawn one shared Full-Cone EIM transport worker.
pub(crate) struct EimTransportConfig {
    pub(crate) ctx: Arc<EngineContext>,
    pub(crate) app_src: SocketAddr,
    pub(crate) outbound: UdpOutboundKey,
    pub(crate) action: RuleAction,
    pub(crate) node: Option<UpstreamRoute>,
    pub(crate) nic: Option<String>,
    pub(crate) nic_missing_policy: NicMissingPolicy,
    pub(crate) guard: OutboundGuard,
    pub(crate) pid: u32,
    pub(crate) process_name: String,
    pub(crate) process_path: String,
    pub(crate) idle_timeout: Duration,
    pub(crate) reply: EimReplySink,
    pub(crate) initial_dst: SocketAddr,
}

/// Handle held by packet loops (`TunStack`, `SystemUdpState`, etc.) for a
/// shared Full-Cone EIM transport.
pub(crate) struct EimTransportHandle {
    pub(crate) tx: mpsc::Sender<EimCommand>,
    drop_tx: mpsc::UnboundedSender<SocketAddr>,
    pub(crate) last_active: Instant,
}

impl EimTransportHandle {
    pub(crate) fn is_closed(&self) -> bool {
        self.tx.is_closed()
    }

    #[cfg(test)]
    pub(crate) fn closed_for_test() -> Self {
        let (tx, rx) = mpsc::channel(1);
        drop(rx);
        let (drop_tx, _drop_rx) = mpsc::unbounded_channel();
        Self {
            tx,
            drop_tx,
            last_active: Instant::now(),
        }
    }

    #[allow(clippy::result_large_err)]
    pub(crate) fn try_send(
        &mut self,
        pkt: EimOutboundPacket,
    ) -> std::result::Result<(), mpsc::error::TrySendError<EimCommand>> {
        self.last_active = Instant::now();
        self.tx.try_send(EimCommand::Send(pkt))
    }

    /// Priority subflow eviction on policy reload; never dropped even when the
    /// outbound datagram channel is full.
    pub(crate) fn drop_flow(&self, orig_dst: SocketAddr) {
        let _ = self.drop_tx.send(orig_dst);
    }
}

/// Spawn a shared Full-Cone EIM + EIF UDP transport task on `rt`.
pub(crate) fn spawn_eim_transport(
    rt: &tokio::runtime::Handle,
    cfg: EimTransportConfig,
) -> EimTransportHandle {
    let (tx, rx) = mpsc::channel(EIM_CHANNEL_CAPACITY);
    let (drop_tx, drop_rx) = mpsc::unbounded_channel();
    rt.spawn(run_eim_transport(cfg, rx, drop_rx));
    EimTransportHandle {
        tx,
        drop_tx,
        last_active: Instant::now(),
    }
}

/// Dual-socket holder for `Direct` Full-Cone EIM traffic:
/// - `wan` is always bound via a public probe destination so physical
///   `IP_UNICAST_IF` and source-IP pinning never get skipped when the first
///   datagram happens to be a LAN/loopback discovery packet (e.g. RakNet).
/// - `bypass` serves destinations routed around the tunnel (loopback, LAN,
///   secondary NICs) without forcing WAN `IP_UNICAST_IF`.
struct DirectSockets {
    wan: Option<UdpSocket>,
    wan_local: Option<SocketAddr>,
    wan_gen: u64,
    wan_unreach_streak: u32,
    bypass: Option<UdpSocket>,
    bypass_local: Option<SocketAddr>,
}

const DIRECT_UNREACH_REBUILD_THRESHOLD: u32 = 3;

fn wan_probe_dst(app_src: SocketAddr) -> SocketAddr {
    if app_src.is_ipv4() {
        SocketAddr::from((Ipv4Addr::new(8, 8, 8, 8), 53))
    } else {
        SocketAddr::from((
            Ipv6Addr::new(0x2001, 0x4860, 0x4860, 0, 0, 0, 0, 0x8888),
            53,
        ))
    }
}

fn any_addr_for(app_src: SocketAddr) -> IpAddr {
    if app_src.is_ipv4() {
        Ipv4Addr::UNSPECIFIED.into()
    } else {
        Ipv6Addr::UNSPECIFIED.into()
    }
}

fn bypass_guard(guard: OutboundGuard) -> OutboundGuard {
    if guard.applies_with_explicit_nic() {
        guard
    } else {
        OutboundGuard::None
    }
}

fn use_bypass_slot(action: &RuleAction, guard: OutboundGuard, dst_ip: IpAddr) -> bool {
    matches!(action, RuleAction::Direct) && guard.routed_around_tunnel(dst_ip)
}

fn is_addr_not_avail(err: &std::io::Error) -> bool {
    err.kind() == std::io::ErrorKind::AddrNotAvailable || err.raw_os_error() == Some(10049)
}

fn is_unreach_error(err: &std::io::Error) -> bool {
    matches!(
        err.kind(),
        std::io::ErrorKind::NetworkUnreachable | std::io::ErrorKind::HostUnreachable
    ) || matches!(err.raw_os_error(), Some(10051 | 10065))
}

/// Update the consecutive unreachable counter and return `true` when the `wan`
/// direct socket should be closed and rebuilt on the current physical egress.
fn should_rebuild_direct_wan(err: &std::io::Error, unreach_streak: &mut u32) -> bool {
    if is_addr_not_avail(err) {
        *unreach_streak = 0;
        return true;
    }
    if is_unreach_error(err) {
        *unreach_streak = unreach_streak.saturating_add(1);
        if *unreach_streak >= DIRECT_UNREACH_REBUILD_THRESHOLD {
            *unreach_streak = 0;
            return true;
        }
    }
    false
}

async fn bind_direct_wan(cfg: &EimTransportConfig) -> Result<UdpSocket> {
    let any = any_addr_for(cfg.app_src);
    let probe = wan_probe_dst(cfg.app_src);
    bind_udp(
        probe,
        any,
        cfg.nic.as_deref(),
        cfg.nic_missing_policy,
        cfg.guard,
    )
    .await
}

async fn bind_direct_bypass(cfg: &EimTransportConfig, dst: SocketAddr) -> Result<UdpSocket> {
    let any = any_addr_for(cfg.app_src);
    bind_udp(
        canonical(dst),
        any,
        cfg.nic.as_deref(),
        cfg.nic_missing_policy,
        bypass_guard(cfg.guard),
    )
    .await
}

fn peer_proxy_hop(peer: &EimPeer) -> Option<SocketAddr> {
    match peer {
        EimPeer::Direct(_) => None,
        EimPeer::Socks5 { hop, .. }
        | EimPeer::Shadowsocks { hop, .. }
        | EimPeer::Chain { hop, .. }
        | EimPeer::Vpn { hop, .. } => Some(*hop),
    }
}

fn proxy_uses_dynamic_egress(cfg: &EimTransportConfig, hop: SocketAddr) -> bool {
    cfg.nic.is_none()
        && cfg.guard.egress_generation() != 0
        && !hop.ip().is_loopback()
        && !cfg.guard.routed_around_tunnel(hop.ip())
}

const NO_REPLY_WARN_MIN_PACKETS: u64 = 8;
const NO_REPLY_WARN_AFTER: Duration = Duration::from_secs(6);

fn should_warn_proxied_no_reply(
    ever_replied: bool,
    warned: bool,
    sent_packets: u64,
    first_send: Option<Instant>,
) -> bool {
    !ever_replied
        && !warned
        && sent_packets >= NO_REPLY_WARN_MIN_PACKETS
        && first_send.is_some_and(|t| t.elapsed() >= NO_REPLY_WARN_AFTER)
}

async fn rebuild_proxied_eim(
    cfg: &EimTransportConfig,
    peer: &mut EimPeer,
    ctl: &mut Option<TcpStream>,
    proxy_egress_gen: &mut u64,
    proxy_dynamic_egress: &mut bool,
    proxy_unreach_streak: &mut u32,
    invalidate_os: bool,
) -> bool {
    #[cfg(windows)]
    if invalidate_os && matches!(cfg.guard, OutboundGuard::WindowsUnicastIf { .. }) {
        super::windows_egress::invalidate();
    }
    #[cfg(not(windows))]
    let _ = invalidate_os;
    match open_eim_socket(cfg).await {
        Ok((new_peer, new_ctl)) => {
            *proxy_dynamic_egress =
                peer_proxy_hop(&new_peer).is_some_and(|hop| proxy_uses_dynamic_egress(cfg, hop));
            *peer = new_peer;
            *ctl = new_ctl;
            *proxy_egress_gen = cfg.guard.egress_generation();
            *proxy_unreach_streak = 0;
            true
        }
        Err(_) => false,
    }
}

async fn rebuild_direct_wan(
    cfg: &EimTransportConfig,
    direct: &mut DirectSockets,
    subflows: &mut HashMap<SocketAddr, SubflowEntry>,
) -> bool {
    direct.wan = None;
    direct.wan_local = None;
    direct.wan_unreach_streak = 0;
    #[cfg(windows)]
    if matches!(cfg.guard, OutboundGuard::WindowsUnicastIf { .. }) {
        super::windows_egress::invalidate();
    }
    let next_gen = cfg.guard.egress_generation();
    match bind_direct_wan(cfg).await {
        Ok(sock) => {
            direct.wan_local = sock.local_addr().ok();
            direct.wan = Some(sock);
            direct.wan_gen = next_gen;
            for sub in subflows.values_mut() {
                sub.registered_direct_tuple = false;
            }
            true
        }
        Err(err) => {
            direct.wan_gen = next_gen;
            tracing::warn!(%err, app = %cfg.app_src, "TUN EIM direct WAN socket rebuild failed");
            false
        }
    }
}

enum EimPeer {
    Direct(DirectSockets),
    Socks5 {
        sock: UdpSocket,
        hop: SocketAddr,
    },
    Shadowsocks {
        sock: UdpSocket,
        session: shadowsocks::UdpSession,
        hop: SocketAddr,
    },
    Chain {
        sock: UdpSocket,
        chain: Box<UdpChain>,
        hop: SocketAddr,
    },
    /// Inside a VPN link; replies are framed like a SOCKS5 relay's.
    Vpn {
        relay: Box<crate::vpn::VpnRelay>,
        hop: SocketAddr,
    },
}

struct SubflowEntry {
    flow: FlowGuard,
    _alive: Option<SubflowAliveGuard>,
    name: NameProbe,
    last_active: Instant,
    target_domain: Option<String>,
    named: bool,
    is_fake_ip: bool,
    is_quic: bool,
    direct_dst: Option<SocketAddr>,
    resolved_target: Option<wire::Target>,
    socks5_hdr: Option<Vec<u8>>,
    registered_direct_tuple: bool,
    eif_created: bool,
}

fn insert_lru<K: Eq + std::hash::Hash + Copy, V>(
    map: &mut HashMap<K, (V, Instant)>,
    key: K,
    value: V,
    now: Instant,
) {
    if !map.contains_key(&key) && map.len() >= MAX_SUBFLOWS_PER_TRANSPORT {
        if let Some((&oldest_key, _)) = map.iter().min_by_key(|(_, (_, ts))| *ts) {
            map.remove(&oldest_key);
        }
    }
    map.insert(key, (value, now));
}

fn insert_lru_owned<K: Eq + std::hash::Hash + Clone, V>(
    map: &mut HashMap<K, (V, Instant)>,
    key: K,
    value: V,
    now: Instant,
) {
    if !map.contains_key(&key) && map.len() >= MAX_SUBFLOWS_PER_TRANSPORT {
        if let Some(oldest_key) = map
            .iter()
            .min_by_key(|(_, (_, ts))| *ts)
            .map(|(k, _)| k.clone())
        {
            map.remove(&oldest_key);
        }
    }
    map.insert(key, (value, now));
}

fn purge_subflow_mappings(
    orig_dst: SocketAddr,
    real_to_fake: &mut HashMap<SocketAddr, (SocketAddr, Instant)>,
    domain_to_fake: &mut HashMap<(String, u16), (SocketAddr, Instant)>,
) {
    real_to_fake.retain(|_, (fake, _)| *fake != orig_dst);
    domain_to_fake.retain(|_, (fake, _)| *fake != orig_dst);
}

fn reap_and_bound_subflows(
    subflows: &mut HashMap<SocketAddr, SubflowEntry>,
    real_to_fake: &mut HashMap<SocketAddr, (SocketAddr, Instant)>,
    domain_to_fake: &mut HashMap<(String, u16), (SocketAddr, Instant)>,
    idle_timeout: Duration,
    ensure_room_for_one: bool,
) {
    let stale: Vec<SocketAddr> = subflows
        .iter()
        .filter(|(_, s)| s.flow.is_aborted() || s.last_active.elapsed() >= idle_timeout)
        .map(|(k, _)| *k)
        .collect();
    for k in stale {
        if let Some(sub) = subflows.remove(&k) {
            sub.flow.close();
            purge_subflow_mappings(k, real_to_fake, domain_to_fake);
        }
    }
    if ensure_room_for_one && subflows.len() >= MAX_SUBFLOWS_PER_TRANSPORT {
        if let Some(oldest) = subflows
            .iter()
            .min_by_key(|(_, s)| s.last_active)
            .map(|(k, _)| *k)
        {
            if let Some(sub) = subflows.remove(&oldest) {
                sub.flow.close();
                purge_subflow_mappings(oldest, real_to_fake, domain_to_fake);
            }
        }
    }
}

async fn open_eim_socket(cfg: &EimTransportConfig) -> Result<(EimPeer, Option<TcpStream>)> {
    match &cfg.action {
        RuleAction::Direct | RuleAction::DirectNic(_) => {
            let mut direct = DirectSockets {
                wan: None,
                wan_local: None,
                wan_gen: cfg.guard.egress_generation(),
                wan_unreach_streak: 0,
                bypass: None,
                bypass_local: None,
            };
            if use_bypass_slot(&cfg.action, cfg.guard, canonical(cfg.initial_dst).ip()) {
                let sock = bind_direct_bypass(cfg, cfg.initial_dst).await?;
                direct.bypass_local = sock.local_addr().ok();
                direct.bypass = Some(sock);
            } else {
                let sock = bind_direct_wan(cfg).await?;
                direct.wan_local = sock.local_addr().ok();
                direct.wan_gen = cfg.guard.egress_generation();
                direct.wan = Some(sock);
            }
            Ok((EimPeer::Direct(direct), None))
        }
        RuleAction::Proxy(_) => {
            let route = cfg.node.as_ref().context("缺少代理节点")?;
            ensure!(
                route.carries_udp(),
                "仅支持已启用 UDP 的 SOCKS5、Shadowsocks 或 L2TP 上游"
            );
            // The only server dialed from here; a chain's later hops are
            // reached through it.
            let proxy = route.entry();
            if proxy.protocol.is_vpn() {
                let link = crate::vpn::Egress {
                    loop_guard: &cfg.ctx.loop_guard,
                    outbound: cfg.guard,
                    nic: cfg.nic.as_deref(),
                    nic_missing_policy: cfg.nic_missing_policy,
                }
                .open(route, |server| {
                    ensure!(
                        !cfg.ctx
                            .loop_guard
                            .targets_listener(&server.ip().to_string(), server.port()),
                        "TUN 上游指向本地代理端口"
                    );
                    Ok(())
                })
                .await?;
                let relay = Box::new(link.relay()?);
                return Ok((
                    EimPeer::Vpn {
                        relay,
                        hop: link.server,
                    },
                    None,
                ));
            }
            let mut hops = resolve_proxy_hops(proxy).await?;
            order_udp_hops(&mut hops, proxy.protocol, cfg.guard);
            ensure!(
                !serves_the_node_for(&cfg.ctx, cfg.pid, &cfg.process_path, &hops).await,
                "程序自身就是本地代理节点，不再送回节点"
            );
            let nic = cfg.nic.as_deref().or(proxy.bind_nic_id.as_deref());
            let mut last_err = None;
            let mut opened = None;
            for hop in hops {
                let hop_ip_str = hop.ip().to_string();
                if cfg.ctx.loop_guard.targets_listener(&hop_ip_str, hop.port()) {
                    last_err = Some(anyhow::anyhow!("TUN 上游指向本地代理端口"));
                    continue;
                }
                let attempt: Result<(EimPeer, Option<TcpStream>, SocketAddr, SocketAddr)> = async {
                    if route.is_chain() {
                        // Every control connection and the datagrams leave the same way.
                        let member = match nic {
                            Some(id) => Some(resolve_interface(hop, id).await),
                            None => None,
                        };
                        let nic = member.as_deref();
                        let (chain, relay) = UdpChain::connect(route, hop, || {
                            dial_raw(&cfg.ctx, hop, nic, cfg.nic_missing_policy, cfg.guard)
                        })
                        .await?;
                        let any: IpAddr = if hop.is_ipv4() {
                            Ipv4Addr::UNSPECIFIED.into()
                        } else {
                            Ipv6Addr::UNSPECIFIED.into()
                        };
                        let sock =
                            bind_udp(hop, any, nic, cfg.nic_missing_policy, cfg.guard).await?;
                        let local = sock.local_addr()?;
                        ensure!(canonical(local) != relay, "代理链 UDP 地址回环");
                        ensure!(
                            !cfg.ctx
                                .loop_guard
                                .targets_listener(&relay.ip().to_string(), relay.port()),
                            "TUN 上游指向本地代理端口"
                        );
                        sock.connect(relay).await?;
                        cfg.ctx.loop_guard.record_server(proxy, hop.ip());
                        let chain = Box::new(chain);
                        Ok((EimPeer::Chain { sock, chain, hop }, None, local, relay))
                    } else if proxy.protocol == ProxyProtocol::Shadowsocks {
                        let ss = shadowsocks::UdpSession::from_node(proxy)?;
                        let any: IpAddr = if hop.is_ipv4() {
                            Ipv4Addr::UNSPECIFIED.into()
                        } else {
                            Ipv6Addr::UNSPECIFIED.into()
                        };
                        let sock =
                            bind_udp(hop, any, nic, cfg.nic_missing_policy, cfg.guard).await?;
                        let local = sock.local_addr()?;
                        ensure!(canonical(local) != hop, "Shadowsocks UDP 地址回环");
                        sock.connect(hop).await?;
                        cfg.ctx.loop_guard.record_server(proxy, hop.ip());
                        Ok((
                            EimPeer::Shadowsocks {
                                sock,
                                session: ss,
                                hop,
                            },
                            None,
                            local,
                            hop,
                        ))
                    } else {
                        let member = match nic {
                            Some(id) => Some(resolve_interface(hop, id).await),
                            None => None,
                        };
                        let nic = member.as_deref();
                        let mut ctl =
                            dial_raw(&cfg.ctx, hop, nic, cfg.nic_missing_policy, cfg.guard).await?;
                        crate::udp_socket::configure_tcp_keepalive(&ctl);
                        let sock = bind_udp(
                            hop,
                            ctl.local_addr()?.ip().to_canonical(),
                            nic,
                            cfg.nic_missing_policy,
                            cfg.guard,
                        )
                        .await?;
                        let local_addr = sock.local_addr()?;
                        let local = canonical(local_addr);
                        let assoc_host = crate::udp_socket::socks5_udp_associate_zero(hop);
                        let assoc = socks5::request(
                            &mut ctl,
                            Credentials::of(proxy),
                            socks5::UDP_ASSOCIATE,
                            assoc_host,
                            0,
                        );
                        let (host, port) = tokio::time::timeout(CONNECT_TIMEOUT, assoc).await??;
                        ensure!(port != 0, "SOCKS5 UDP 中继端口无效");
                        let relay_ip = crate::udp_socket::resolve_socks5_relay_host(
                            &host,
                            &proxy.host,
                            hop.ip(),
                        )?;
                        let relay = SocketAddr::new(relay_ip, port);
                        ensure!(local != relay, "SOCKS5 UDP 中继地址回环");
                        ensure!(
                            !cfg.ctx
                                .loop_guard
                                .targets_listener(&relay_ip.to_string(), port),
                            "TUN 上游指向本地代理端口"
                        );
                        sock.connect(relay).await?;
                        cfg.ctx.loop_guard.record_server(proxy, hop.ip());
                        Ok((EimPeer::Socks5 { sock, hop }, Some(ctl), local_addr, relay))
                    }
                }
                .await;
                match attempt {
                    Ok((peer, ctl, local, remote)) => {
                        let tuple = OutboundFiveTuple {
                            proto: TransportProtocol::Udp,
                            local,
                            remote,
                        };
                        cfg.ctx.loop_guard.register_outbound_socket(tuple);
                        opened = Some((peer, ctl));
                        break;
                    }
                    Err(err) => last_err = Some(err),
                }
            }
            opened
                .ok_or_else(|| last_err.unwrap_or_else(|| anyhow::anyhow!("无法解析代理节点地址")))
        }
        _ => bail!("不支持的 TUN UDP 路由动作"),
    }
}

fn is_valid_reply_src(
    app_src: SocketAddr,
    reply_src: SocketAddr,
    ever_sent_loopback: bool,
) -> bool {
    if reply_src.is_ipv4() != app_src.is_ipv4() || reply_src.port() == 0 {
        return false;
    }
    let ip = reply_src.ip().to_canonical();
    if ip.is_unspecified() || ip.is_multicast() || matches!(ip, IpAddr::V4(v4) if v4.is_broadcast())
    {
        return false;
    }
    if ip.is_loopback() && !ever_sent_loopback {
        return false;
    }
    true
}

fn resolve_proxy_reply_src(
    target: &wire::Target,
    app_src: SocketAddr,
    subflows: &HashMap<SocketAddr, SubflowEntry>,
    real_to_fake: &mut HashMap<SocketAddr, (SocketAddr, Instant)>,
    domain_to_fake: &mut HashMap<(String, u16), (SocketAddr, Instant)>,
    now: Instant,
) -> Option<SocketAddr> {
    if let Some(ip) = target.ip() {
        let peer = SocketAddr::new(ip.to_canonical(), target.port);
        if subflows.contains_key(&peer) {
            return Some(peer);
        }
        if let Some((fake_dst, ts)) = real_to_fake.get_mut(&peer) {
            *ts = now;
            return Some(*fake_dst);
        }
        // If a FakeIP subflow on this port was sent as a domain name, bind the
        // remote proxy's resolved reply IP back to that FakeIP destination.
        let fake_match = subflows
            .iter()
            .filter(|(dst, sub)| {
                sub.is_fake_ip && dst.port() == peer.port() && dst.is_ipv4() == app_src.is_ipv4()
            })
            .max_by_key(|(_, sub)| sub.last_active)
            .map(|(dst, _)| *dst);
        if let Some(fake_dst) = fake_match {
            insert_lru(real_to_fake, peer, fake_dst, now);
            return Some(fake_dst);
        }
        return Some(peer);
    }
    let key = (target.host.to_ascii_lowercase(), target.port);
    if let Some((fake_dst, ts)) = domain_to_fake.get_mut(&key) {
        *ts = now;
        return Some(*fake_dst);
    }
    None
}

async fn resolve_direct_fake_dst(
    cfg: &EimTransportConfig,
    domain: &str,
    orig_dst: SocketAddr,
) -> Option<SocketAddr> {
    let dns = cfg.ctx.dns_cfg.load_full();
    let app_is_v4 = cfg.app_src.is_ipv4();
    crate::dns::resolve_direct(domain, orig_dst.port())
        .await
        .ok()
        .and_then(|all| {
            all.into_iter()
                .map(canonical)
                .filter(|a| direct_fake_candidate_allowed(*a, app_is_v4, cfg.guard))
                .take(8)
                .find(|a| {
                    let ip_str = a.ip().to_string();
                    !cfg.ctx.loop_guard.targets_listener(&ip_str, a.port())
                        && !(dns.bypass_lan_multicast && is_multicast_or_link_local(a.ip()))
                        && direct_ip_allowed_for(
                            &cfg.ctx,
                            &cfg.action,
                            &cfg.process_name,
                            &cfg.process_path,
                            Some(domain),
                            *a,
                            TransportProtocol::Udp,
                        )
                })
        })
}

async fn run_eim_transport(
    cfg: EimTransportConfig,
    mut rx: mpsc::Receiver<EimCommand>,
    mut drop_rx: mpsc::UnboundedReceiver<SocketAddr>,
) {
    let start = Instant::now();
    let proxied = matches!(cfg.outbound, UdpOutboundKey::Proxy { .. });
    let log_label = if cfg.process_name.is_empty() {
        "tun"
    } else {
        cfg.process_name.as_str()
    };

    let (mut peer, mut ctl) = match open_eim_socket(&cfg).await {
        Ok(opened) => opened,
        Err(err) => {
            let reason = crate::failure::classify(&err, proxied);
            let tag = udp_open_tag(&err, proxied);
            crate::failure::log_dial_failure(
                cfg.ctx.telemetry.mem_logs(),
                log_label,
                cfg.initial_dst,
                proxied,
                format!(
                    "TUN EIM UDP open failed -> {} ({reason:?}, {tag})",
                    cfg.initial_dst
                ),
            );
            // Drain any queued outbound packets and mark at most the first flow
            // as failed so a shared dial error does not storm `upstream_failures`.
            rx.close();
            let mut failed_one = false;
            while let Ok(cmd) = rx.try_recv() {
                if let EimCommand::Send(pkt) = cmd {
                    if let Some(flow) = pkt.flow {
                        if !failed_one {
                            flow.fail_with(reason);
                            failed_one = true;
                        } else {
                            flow.close();
                        }
                    }
                }
            }
            return;
        }
    };

    let setup_rtt_ms = start.elapsed().as_millis().min(u32::MAX as u128) as u32;
    let idle = cfg.idle_timeout;
    let mut subflows: HashMap<SocketAddr, SubflowEntry> = HashMap::new();
    let mut real_to_fake: HashMap<SocketAddr, (SocketAddr, Instant)> = HashMap::new();
    let mut domain_to_fake: HashMap<(String, u16), (SocketAddr, Instant)> = HashMap::new();
    let mut ever_sent_loopback = false;
    let mut ever_replied = false;
    let mut had_subflow = false;
    let mut fatal_reason: Option<FailureReason> = None;
    let mut proxy_dynamic_egress =
        peer_proxy_hop(&peer).is_some_and(|hop| proxy_uses_dynamic_egress(&cfg, hop));
    let mut proxy_egress_gen = cfg.guard.egress_generation();
    let mut proxy_unreach_streak = 0u32;
    let mut proxy_rebuild_not_before: Option<Instant> = None;
    let mut proxied_sent_packets = 0u64;
    let mut first_proxied_send: Option<Instant> = None;
    let mut warned_no_reply = false;
    let mut rbuf = vec![0u8; 65_535];
    let mut bypass_rbuf = if matches!(&peer, EimPeer::Direct(d) if d.bypass.is_some()) {
        vec![0u8; 65_535]
    } else {
        Vec::new()
    };
    let mut send_buf = Vec::new();
    let mut ctl_buf = [0u8; 1];
    let mut last_policy_ptrs: Option<(
        Arc<CompiledRuleSnapshot>,
        Arc<AdvancedProtectionConfig>,
        Arc<DnsAndLeakConfig>,
    )> = None;

    let deadline = tokio::time::sleep(idle);
    tokio::pin!(deadline);

    loop {
        tokio::select! {
            biased;
            // 1. Priority subflow eviction from hot reload.
            maybe_drop = drop_rx.recv() => {
                match maybe_drop {
                    Some(drop_dst) => {
                        if let Some(sub) = subflows.remove(&drop_dst) {
                            sub.flow.close();
                            purge_subflow_mappings(drop_dst, &mut real_to_fake, &mut domain_to_fake);
                        }
                        if had_subflow && subflows.is_empty() {
                            break;
                        }
                    }
                    None => break,
                }
            }
            // 2. Cooperative user-initiated flow abort.
            aborted_dst = poll_fn(|cx| {
                for (&dst, sub) in &subflows {
                    if sub.flow.poll_aborted(cx).is_ready() {
                        return Poll::Ready(dst);
                    }
                }
                Poll::Pending
            }) => {
                if let Some(sub) = subflows.remove(&aborted_dst) {
                    sub.flow.close();
                    purge_subflow_mappings(aborted_dst, &mut real_to_fake, &mut domain_to_fake);
                }
                if had_subflow && subflows.is_empty() {
                    break;
                }
            }
            // 3. SOCKS5 TCP control channel liveness.
            ctl_res = async {
                match (ctl.as_mut(), &peer) {
                    (Some(stream), _) => stream.read(&mut ctl_buf).await,
                    // A chain ends when any hop's control connection does.
                    (None, EimPeer::Chain { chain, .. }) => chain.closed().await.map(|()| 0),
                    (None, _) => std::future::pending().await,
                }
            } => {
                match ctl_res {
                    Ok(0) => {}
                    Ok(_) => {
                        fatal_reason = Some(FailureReason::Reset);
                    }
                    Err(err) => {
                        let reason = crate::failure::io_reason(err.kind());
                        cfg.ctx.telemetry.mem_logs().push_sampled(
                            MemLogLevel::Warn,
                            MemLogCategory::Error,
                            log_label,
                            format!(
                                "TUN EIM UDP control channel closed ({}) ({reason:?})",
                                cfg.app_src
                            ),
                        );
                        fatal_reason = Some(reason);
                    }
                }
                break;
            }
            // 4. Per-subflow idle reaping & transport shutdown when empty.
            _ = &mut deadline => {
                reap_and_bound_subflows(
                    &mut subflows,
                    &mut real_to_fake,
                    &mut domain_to_fake,
                    idle,
                    false,
                );
                if subflows.is_empty() {
                    break;
                }
                let next_wake = subflows
                    .values()
                    .map(|s| s.last_active + idle)
                    .min()
                    .map(|t| {
                        let rem = t.saturating_duration_since(Instant::now());
                        tokio::time::Instant::now() + rem.max(Duration::from_millis(50))
                    })
                    .unwrap_or_else(|| tokio::time::Instant::now() + idle);
                deadline.as_mut().reset(next_wake);
            }
            // 5. Outbound datagrams (EIM).
            maybe_cmd = rx.recv() => {
                let Some(cmd) = maybe_cmd else { break; };
                let pkt = match cmd {
                    EimCommand::DropFlow(drop_dst) => {
                        if let Some(sub) = subflows.remove(&drop_dst) {
                            sub.flow.close();
                            purge_subflow_mappings(drop_dst, &mut real_to_fake, &mut domain_to_fake);
                        }
                        if had_subflow && subflows.is_empty() {
                            break;
                        }
                        continue;
                    }
                    EimCommand::Send(pkt) => pkt,
                };
                let now = Instant::now();
                let orig_dst = pkt.orig_dst;
                if let Some(flow) = pkt.flow {
                    flow.set_rtt_ms(setup_rtt_ms);
                    if let Some(old) = subflows.remove(&orig_dst) {
                        old.flow.close();
                    }
                    reap_and_bound_subflows(
                        &mut subflows,
                        &mut real_to_fake,
                        &mut domain_to_fake,
                        idle,
                        true,
                    );
                    let name = NameProbe::new(&flow);
                    subflows.insert(
                        orig_dst,
                        SubflowEntry {
                            flow,
                            _alive: pkt.alive,
                            name,
                            last_active: now,
                            target_domain: pkt.target_domain,
                            named: pkt.named,
                            is_fake_ip: pkt.is_fake_ip,
                            is_quic: looks_like_quic_packet(&pkt.payload),
                            direct_dst: None,
                            resolved_target: None,
                            socks5_hdr: None,
                            registered_direct_tuple: false,
                            eif_created: false,
                        },
                    );
                    had_subflow = true;
                } else if !subflows.contains_key(&orig_dst) {
                    // Subflow was already evicted by DropFlow/abort; drop stale queued packet.
                    continue;
                }

                // DNS query inspection on port 53 (loop guard & non-A/AAAA filter).
                if orig_dst.port() == 53 {
                    let protection = cfg.ctx.protection.load_full();
                    if let Some(reason) =
                        cfg.ctx
                            .loop_guard
                            .check_dns_query(&pkt.payload, proxied, &protection)
                    {
                        cfg.ctx.telemetry.mem_logs().push(
                            MemLogLevel::Warn,
                            MemLogCategory::Bypass,
                            "dns-guard",
                            format!("Blocked UDP DNS query ({log_label}) -> {orig_dst}: {reason:?}"),
                        );
                        continue;
                    }
                }

                if let Some(sub) = subflows.get_mut(&orig_dst) {
                    sub.last_active = now;
                    sub.is_quic |= looks_like_quic_packet(&pkt.payload);
                    sub.name.datagram(&sub.flow, &pkt.payload);
                }

                // Prepare per-subflow upstream addressing if not yet resolved.
                let send_res = match &mut peer {
                    EimPeer::Direct(direct) => {
                        let resolved_dst = {
                            let sub = subflows.get(&orig_dst).unwrap();
                            if let Some(dst) = sub.direct_dst {
                                Some(dst)
                            } else if sub.is_fake_ip {
                                None
                            } else {
                                Some(canonical(orig_dst))
                            }
                        };
                        let upstream_dst = match resolved_dst {
                            Some(dst) => dst,
                            None => {
                                let domain = subflows
                                    .get(&orig_dst)
                                    .and_then(|s| s.target_domain.clone());
                                let Some(domain) = domain else {
                                    if let Some(sub) = subflows.remove(&orig_dst) {
                                        sub.flow.fail_with(FailureReason::Resolve);
                                    }
                                    continue;
                                };
                                let Some(real) =
                                    resolve_direct_fake_dst(&cfg, &domain, orig_dst).await
                                else {
                                    if let Some(sub) = subflows.remove(&orig_dst) {
                                        sub.flow.fail_with(FailureReason::Resolve);
                                    }
                                    continue;
                                };
                                if let Some(sub) = subflows.get_mut(&orig_dst) {
                                    sub.direct_dst = Some(real);
                                }
                                insert_lru(&mut real_to_fake, real, orig_dst, now);
                                real
                            }
                        };
                        if upstream_dst.ip().is_loopback() {
                            ever_sent_loopback = true;
                        }
                        let is_bypass = use_bypass_slot(&cfg.action, cfg.guard, upstream_dst.ip());
                        let local_for_slot = if is_bypass {
                            if direct.bypass.is_none() {
                                match bind_direct_bypass(&cfg, upstream_dst).await {
                                    Ok(sock) => {
                                        direct.bypass_local = sock.local_addr().ok();
                                        direct.bypass = Some(sock);
                                        if bypass_rbuf.is_empty() {
                                            bypass_rbuf.resize(65_535, 0);
                                        }
                                    }
                                    Err(err) => {
                                        tracing::warn!(
                                            %err,
                                            dst = %upstream_dst,
                                            "TUN EIM direct bypass socket bind failed"
                                        );
                                        continue;
                                    }
                                }
                            }
                            direct.bypass_local
                        } else {
                            let live_gen = cfg.guard.egress_generation();
                            if (direct.wan.is_none() || direct.wan_gen != live_gen)
                                && !rebuild_direct_wan(&cfg, direct, &mut subflows).await
                            {
                                continue;
                            }
                            direct.wan_local
                        };
                        if let Some(sub) = subflows.get_mut(&orig_dst) {
                            if !sub.registered_direct_tuple {
                                if let Some(local) = local_for_slot {
                                    cfg.ctx.loop_guard.register_outbound_socket(OutboundFiveTuple {
                                        proto: TransportProtocol::Udp,
                                        local,
                                        remote: upstream_dst,
                                    });
                                }
                                sub.registered_direct_tuple = true;
                            }
                        }
                        if is_bypass {
                            let Some(sock) = direct.bypass.as_ref() else {
                                continue;
                            };
                            sock.send_to(&pkt.payload, upstream_dst).await
                        } else {
                            let Some(sock) = direct.wan.as_ref() else {
                                continue;
                            };
                            let first = sock.send_to(&pkt.payload, upstream_dst).await;
                            match first {
                                Ok(n) => {
                                    direct.wan_unreach_streak = 0;
                                    Ok(n)
                                }
                                Err(err)
                                    if should_rebuild_direct_wan(
                                        &err,
                                        &mut direct.wan_unreach_streak,
                                    ) =>
                                {
                                    cfg.ctx.telemetry.mem_logs().push_sampled(
                                        MemLogLevel::Warn,
                                        MemLogCategory::Engine,
                                        log_label,
                                        format!(
                                            "TUN EIM rebuilding direct WAN socket after {:?} -> {upstream_dst}",
                                            crate::failure::io_reason(err.kind())
                                        ),
                                    );
                                    if rebuild_direct_wan(&cfg, direct, &mut subflows).await {
                                        if let Some(local) = direct.wan_local {
                                            cfg.ctx.loop_guard.register_outbound_socket(
                                                OutboundFiveTuple {
                                                    proto: TransportProtocol::Udp,
                                                    local,
                                                    remote: upstream_dst,
                                                },
                                            );
                                            if let Some(sub) = subflows.get_mut(&orig_dst) {
                                                sub.registered_direct_tuple = true;
                                            }
                                        }
                                        if let Some(fresh) = direct.wan.as_ref() {
                                            fresh.send_to(&pkt.payload, upstream_dst).await
                                        } else {
                                            Err(err)
                                        }
                                    } else {
                                        Err(err)
                                    }
                                }
                                Err(err) => Err(err),
                            }
                        }
                    }
                    EimPeer::Socks5 { .. }
                    | EimPeer::Shadowsocks { .. }
                    | EimPeer::Chain { .. }
                    | EimPeer::Vpn { .. } => {
                        if proxy_dynamic_egress && cfg.guard.egress_generation() != proxy_egress_gen
                        {
                            cfg.ctx.telemetry.mem_logs().push_sampled(
                                MemLogLevel::Info,
                                MemLogCategory::Engine,
                                log_label,
                                "TUN EIM rebuilding proxied UDP socket after physical egress switch",
                            );
                            if !rebuild_proxied_eim(
                                &cfg,
                                &mut peer,
                                &mut ctl,
                                &mut proxy_egress_gen,
                                &mut proxy_dynamic_egress,
                                &mut proxy_unreach_streak,
                                false,
                            )
                            .await
                            {
                                break;
                            }
                        }
                        let Some(hop) = peer_proxy_hop(&peer) else {
                            unreachable!()
                        };
                        let needs_init = subflows
                            .get(&orig_dst)
                            .is_some_and(|s| s.resolved_target.is_none());
                        if needs_init {
                            let (is_fake_ip, named, target_domain) = {
                                let sub = subflows.get(&orig_dst).unwrap();
                                (sub.is_fake_ip, sub.named, sub.target_domain.clone())
                            };
                            let dst_canon = canonical(orig_dst);
                            if ensure_no_upstream_loop(&cfg.ctx, dst_canon, hop).is_err()
                                || (!is_fake_ip
                                    && !named
                                    && ensure_ipv6_guard(&cfg.ctx, dst_canon, hop).is_err())
                            {
                                if let Some(sub) = subflows.remove(&orig_dst) {
                                    sub.flow.block();
                                }
                                continue;
                            }
                            let mut asked = if let Some(host) = target_domain
                                .as_deref()
                                .filter(|_| dst_canon.ip().is_unspecified() || is_fake_ip || named)
                            {
                                wire::Target {
                                    host: host.trim_end_matches('.').to_ascii_lowercase(),
                                    port: dst_canon.port(),
                                }
                            } else {
                                wire::Target {
                                    host: dst_canon.ip().to_canonical().to_string(),
                                    port: dst_canon.port(),
                                }
                            };
                            if let Some(route) = cfg.node.as_ref() {
                                if !route.exit.dns.is_empty() {
                                    let resolved = crate::dns::resolve_through(
                                        &route.exit,
                                        &asked.host,
                                        |h, p| {
                                            tunnel_to_route(
                                                &cfg.ctx,
                                                cfg.nic.as_deref(),
                                                cfg.nic_missing_policy,
                                                cfg.guard,
                                                route,
                                                h,
                                                p,
                                            )
                                        },
                                    )
                                    .await;
                                    match resolved {
                                        Ok(Some(ip)) => {
                                            let ip = ip.to_canonical();
                                            let real = SocketAddr::new(ip, dst_canon.port());
                                            asked.host = ip.to_string();
                                            if real != orig_dst {
                                                insert_lru(&mut real_to_fake, real, orig_dst, now);
                                            }
                                        }
                                        Ok(None) => {}
                                        Err(_) => {
                                            if let Some(sub) = subflows.remove(&orig_dst) {
                                                sub.flow.fail_with(FailureReason::Resolve);
                                            }
                                            continue;
                                        }
                                    }
                                }
                            }
                            if (is_fake_ip || named) && asked.ip().is_none() {
                                insert_lru_owned(
                                    &mut domain_to_fake,
                                    (asked.host.clone(), asked.port),
                                    orig_dst,
                                    now,
                                );
                            }
                            if dst_canon.ip().is_loopback()
                                || asked.ip().is_some_and(|ip| ip.is_loopback())
                            {
                                ever_sent_loopback = true;
                            }
                            let socks5_hdr = if matches!(peer, EimPeer::Socks5 { .. }) {
                                match wire::target_header(&asked) {
                                    Some(h) => Some(h),
                                    None => {
                                        if let Some(sub) = subflows.remove(&orig_dst) {
                                            sub.flow.fail();
                                        }
                                        continue;
                                    }
                                }
                            } else {
                                None
                            };
                            if let Some(sub) = subflows.get_mut(&orig_dst) {
                                sub.resolved_target = Some(asked);
                                sub.socks5_hdr = socks5_hdr;
                            }
                        }

                        match &peer {
                            EimPeer::Socks5 { sock, .. } => {
                                let Some(hdr) =
                                    subflows.get(&orig_dst).and_then(|s| s.socks5_hdr.as_deref())
                                else {
                                    continue;
                                };
                                send_buf.clear();
                                send_buf.reserve(hdr.len() + pkt.payload.len());
                                send_buf.extend_from_slice(hdr);
                                send_buf.extend_from_slice(&pkt.payload);
                                sock.send(&send_buf).await
                            }
                            EimPeer::Shadowsocks { sock, session, .. } => {
                                let Some(t) =
                                    subflows.get(&orig_dst).and_then(|s| s.resolved_target.as_ref())
                                else {
                                    continue;
                                };
                                match session.seal(&t.host, t.port, &pkt.payload) {
                                    Ok(sealed) => sock.send(&sealed).await,
                                    Err(_) => {
                                        cfg.ctx.telemetry.mem_logs().push_sampled(
                                            MemLogLevel::Warn,
                                            MemLogCategory::Error,
                                            log_label,
                                            format!(
                                                "TUN EIM Shadowsocks seal failed -> {orig_dst}"
                                            ),
                                        );
                                        continue;
                                    }
                                }
                            }
                            EimPeer::Chain { sock, chain, .. } => {
                                let Some(t) =
                                    subflows.get(&orig_dst).and_then(|s| s.resolved_target.as_ref())
                                else {
                                    continue;
                                };
                                match chain.seal(&t.host, t.port, &pkt.payload) {
                                    Ok(sealed) => sock.send(&sealed).await,
                                    Err(_) => {
                                        cfg.ctx.telemetry.mem_logs().push_sampled(
                                            MemLogLevel::Warn,
                                            MemLogCategory::Error,
                                            log_label,
                                            format!("TUN EIM chain seal failed -> {orig_dst}"),
                                        );
                                        continue;
                                    }
                                }
                            }
                            EimPeer::Vpn { relay, .. } => {
                                let Some(t) =
                                    subflows.get(&orig_dst).and_then(|s| s.resolved_target.as_ref())
                                else {
                                    continue;
                                };
                                match relay.send_to(&t.host, t.port, &pkt.payload).await {
                                    Ok(()) => Ok(pkt.payload.len()),
                                    // One name that does not resolve costs its
                                    // datagram, not the other destinations.
                                    Err(error) => {
                                        cfg.ctx.telemetry.mem_logs().push_sampled(
                                            MemLogLevel::Warn,
                                            MemLogCategory::Error,
                                            log_label,
                                            format!("TUN EIM VPN send failed -> {orig_dst}: {error}"),
                                        );
                                        continue;
                                    }
                                }
                            }
                            EimPeer::Direct(_) => unreachable!(),
                        }
                    }
                };

                match send_res {
                    Ok(_) => {
                        if proxied {
                            proxy_unreach_streak = 0;
                            proxied_sent_packets = proxied_sent_packets.saturating_add(1);
                            first_proxied_send.get_or_insert_with(Instant::now);
                            if should_warn_proxied_no_reply(
                                ever_replied,
                                warned_no_reply,
                                proxied_sent_packets,
                                first_proxied_send,
                            ) {
                                warned_no_reply = true;
                                cfg.ctx.telemetry.mem_logs().push(
                                    MemLogLevel::Warn,
                                    MemLogCategory::Engine,
                                    log_label,
                                    format!(
                                        "TUN EIM proxied UDP received 0 replies after {proxied_sent_packets} packets (check node UDP relay / firewall / NAT)"
                                    ),
                                );
                            }
                        }
                        if let Some(sub) = subflows.get(&orig_dst) {
                            sub.flow.add_bytes(pkt.payload.len() as u64, 0);
                        }
                        deadline.as_mut().reset(tokio::time::Instant::now() + idle);
                    }
                    Err(err) if crate::udp_socket::is_msg_too_long(&err) => {
                        cfg.reply
                            .send_icmp_ptb(cfg.app_src, orig_dst, &pkt.payload, pkt.effective_mtu)
                            .await;
                        cfg.ctx.telemetry.mem_logs().push_sampled(
                            MemLogLevel::Warn,
                            MemLogCategory::Engine,
                            log_label,
                            format!(
                                "TUN EIM UDP exceeded path MTU -> {orig_dst} (notified MTU {})",
                                pkt.effective_mtu
                            ),
                        );
                    }
                    Err(err)
                        if proxied
                            && proxy_dynamic_egress
                            && should_rebuild_direct_wan(&err, &mut proxy_unreach_streak) =>
                    {
                        const PROXY_REBUILD_BACKOFF: Duration = Duration::from_millis(500);
                        if proxy_rebuild_not_before.is_some_and(|t| Instant::now() < t) {
                            continue;
                        }
                        cfg.ctx.telemetry.mem_logs().push_sampled(
                            MemLogLevel::Warn,
                            MemLogCategory::Engine,
                            log_label,
                            format!(
                                "TUN EIM rebuilding proxied UDP socket after {:?} -> {orig_dst}",
                                crate::failure::io_reason(err.kind())
                            ),
                        );
                        if rebuild_proxied_eim(
                            &cfg,
                            &mut peer,
                            &mut ctl,
                            &mut proxy_egress_gen,
                            &mut proxy_dynamic_egress,
                            &mut proxy_unreach_streak,
                            true,
                        )
                        .await
                        {
                            proxy_rebuild_not_before = None;
                        } else if crate::udp_socket::is_transient_udp_error(&err)
                            || is_addr_not_avail(&err)
                        {
                            proxy_rebuild_not_before = Some(Instant::now() + PROXY_REBUILD_BACKOFF);
                            cfg.ctx.telemetry.mem_logs().push_sampled(
                                MemLogLevel::Warn,
                                MemLogCategory::Engine,
                                log_label,
                                format!(
                                    "TUN EIM proxied UDP rebuild failed after transient {:?}; backing off",
                                    crate::failure::io_reason(err.kind())
                                ),
                            );
                        } else {
                            fatal_reason = Some(crate::failure::io_reason(err.kind()));
                            break;
                        }
                    }
                    Err(err) if crate::udp_socket::is_transient_udp_error(&err) => {
                        cfg.ctx.telemetry.mem_logs().push_sampled(
                            MemLogLevel::Warn,
                            MemLogCategory::Error,
                            log_label,
                            format!(
                                "TUN EIM transient send error -> {orig_dst} ({:?})",
                                crate::failure::io_reason(err.kind())
                            ),
                        );
                    }
                    Err(err) => {
                        let reason = crate::failure::io_reason(err.kind());
                        cfg.ctx.telemetry.mem_logs().push_sampled(
                            MemLogLevel::Error,
                            MemLogCategory::Error,
                            log_label,
                            format!("TUN EIM send failed -> {orig_dst} ({reason:?})"),
                        );
                        fatal_reason = Some(reason);
                        break;
                    }
                }
            }
            // 6. Inbound datagrams (Full-Cone EIF), polling Direct `wan` and `bypass` concurrently.
            recv_res = async {
                match &peer {
                    EimPeer::Direct(direct) => match (direct.wan.as_ref(), direct.bypass.as_ref()) {
                        (Some(wan), Some(bypass)) => tokio::select! {
                            res = wan.recv_from(&mut rbuf) => res
                                .map(|(n, from)| (n, Some(from), false))
                                .map_err(|err| (err, false)),
                            res = bypass.recv_from(&mut bypass_rbuf) => res
                                .map(|(n, from)| (n, Some(from), true))
                                .map_err(|err| (err, true)),
                        },
                        (Some(wan), None) => wan
                            .recv_from(&mut rbuf)
                            .await
                            .map(|(n, from)| (n, Some(from), false))
                            .map_err(|err| (err, false)),
                        (None, Some(bypass)) => bypass
                            .recv_from(&mut bypass_rbuf)
                            .await
                            .map(|(n, from)| (n, Some(from), true))
                            .map_err(|err| (err, true)),
                        (None, None) => std::future::pending().await,
                    },
                    EimPeer::Socks5 { sock, .. }
                    | EimPeer::Shadowsocks { sock, .. }
                    | EimPeer::Chain { sock, .. } => sock
                        .recv(&mut rbuf)
                        .await
                        .map(|n| (n, None, false))
                        .map_err(|err| (err, false)),
                    EimPeer::Vpn { relay, .. } => {
                        poll_fn(|cx| relay.poll_recv_framed(cx, &mut rbuf))
                            .await
                            .map(|n| (n, None, false))
                            .map_err(|err| (err, false))
                    }
                }
            } => {
                let (n, direct_from, from_bypass) = match recv_res {
                    Ok((0, _, _)) => continue,
                    Ok(triple) => triple,
                    Err((err, from_bypass))
                        if crate::udp_socket::is_transient_udp_error(&err)
                            || is_addr_not_avail(&err) =>
                    {
                        if !from_bypass {
                            if let EimPeer::Direct(direct) = &mut peer {
                                if should_rebuild_direct_wan(&err, &mut direct.wan_unreach_streak) {
                                    let _ = rebuild_direct_wan(&cfg, direct, &mut subflows).await;
                                }
                            } else if proxy_dynamic_egress
                                && should_rebuild_direct_wan(&err, &mut proxy_unreach_streak)
                            {
                                const PROXY_REBUILD_BACKOFF: Duration = Duration::from_millis(500);
                                if proxy_rebuild_not_before.is_some_and(|t| Instant::now() < t) {
                                    tokio::time::sleep(PROXY_REBUILD_BACKOFF).await;
                                } else if rebuild_proxied_eim(
                                    &cfg,
                                    &mut peer,
                                    &mut ctl,
                                    &mut proxy_egress_gen,
                                    &mut proxy_dynamic_egress,
                                    &mut proxy_unreach_streak,
                                    true,
                                )
                                .await
                                {
                                    proxy_rebuild_not_before = None;
                                } else {
                                    proxy_rebuild_not_before =
                                        Some(Instant::now() + PROXY_REBUILD_BACKOFF);
                                    cfg.ctx.telemetry.mem_logs().push_sampled(
                                        MemLogLevel::Warn,
                                        MemLogCategory::Engine,
                                        log_label,
                                        format!(
                                            "TUN EIM proxied UDP rebuild failed after transient recv {:?}; backing off",
                                            crate::failure::io_reason(err.kind())
                                        ),
                                    );
                                    tokio::time::sleep(PROXY_REBUILD_BACKOFF).await;
                                }
                            }
                        }
                        cfg.ctx.telemetry.mem_logs().push_sampled(
                            MemLogLevel::Warn,
                            MemLogCategory::Error,
                            log_label,
                            format!(
                                "TUN EIM transient recv error ({}) ({:?})",
                                cfg.app_src,
                                crate::failure::io_reason(err.kind())
                            ),
                        );
                        continue;
                    }
                    Err((err, _)) => {
                        let reason = crate::failure::io_reason(err.kind());
                        cfg.ctx.telemetry.mem_logs().push_sampled(
                            MemLogLevel::Error,
                            MemLogCategory::Error,
                            log_label,
                            format!("TUN EIM recv failed ({}) ({reason:?})", cfg.app_src),
                        );
                        fatal_reason = Some(reason);
                        break;
                    }
                };

                let now = Instant::now();
                if proxied {
                    proxy_unreach_streak = 0;
                }
                let owned_payload: Vec<u8>;
                let (reply_src, payload): (SocketAddr, &[u8]) = match &peer {
                    EimPeer::Direct(_) => {
                        let Some(from) = direct_from else { continue; };
                        let peer_addr = canonical(from);
                        let src = if let Some((fake_dst, ts)) = real_to_fake.get_mut(&peer_addr) {
                            *ts = now;
                            *fake_dst
                        } else {
                            peer_addr
                        };
                        let buf = if from_bypass {
                            &bypass_rbuf[..n]
                        } else {
                            &rbuf[..n]
                        };
                        (src, buf)
                    }
                    EimPeer::Socks5 { .. } | EimPeer::Vpn { .. } => {
                        let Some(frame) = wire::Datagram::parse_raw(&rbuf[..n]) else {
                            continue;
                        };
                        let Some(src) = resolve_proxy_reply_src(
                            &frame.target,
                            cfg.app_src,
                            &subflows,
                            &mut real_to_fake,
                            &mut domain_to_fake,
                            now,
                        ) else {
                            continue;
                        };
                        (src, frame.payload)
                    }
                    EimPeer::Shadowsocks { session, .. } => {
                        let Some(((host, port), data)) = session.open(&rbuf[..n]) else {
                            continue;
                        };
                        let target = wire::Target { host, port };
                        let Some(src) = resolve_proxy_reply_src(
                            &target,
                            cfg.app_src,
                            &subflows,
                            &mut real_to_fake,
                            &mut domain_to_fake,
                            now,
                        ) else {
                            continue;
                        };
                        owned_payload = data;
                        (src, &owned_payload)
                    }
                    EimPeer::Chain { chain, .. } => {
                        let Some(((host, port), data)) = chain.open(&rbuf[..n]) else {
                            continue;
                        };
                        let target = wire::Target { host, port };
                        let Some(src) = resolve_proxy_reply_src(
                            &target,
                            cfg.app_src,
                            &subflows,
                            &mut real_to_fake,
                            &mut domain_to_fake,
                            now,
                        ) else {
                            continue;
                        };
                        owned_payload = data;
                        (src, &owned_payload)
                    }
                };

                if !is_valid_reply_src(cfg.app_src, reply_src, ever_sent_loopback) {
                    continue;
                }

                // Re-check EIF-created subflows whenever policy snapshots change.
                let snapshot = cfg.ctx.rules.snapshot();
                let protection = cfg.ctx.protection.load_full();
                let dns = cfg.ctx.dns_cfg.load_full();
                let policy_unchanged = last_policy_ptrs.as_ref().is_some_and(|(r, p, d)| {
                    Arc::ptr_eq(r, &snapshot)
                        && Arc::ptr_eq(p, &protection)
                        && Arc::ptr_eq(d, &dns)
                });
                if !policy_unchanged {
                    let owner = (cfg.pid, cfg.process_name.as_str(), cfg.process_path.as_str());
                    let blocked_eif: Vec<SocketAddr> = subflows
                        .iter()
                        .filter(|(_, s)| s.eif_created)
                        .filter(|(&dst, s)| {
                            let outcome = preview_flow_target(
                                &dns,
                                &snapshot,
                                &cfg.ctx.loop_guard,
                                owner,
                                None,
                                dst,
                                TransportProtocol::Udp,
                            );
                            matches!(
                                outcome.action,
                                RuleAction::Block | RuleAction::AdaptiveGroup { .. }
                            ) || (outcome.rule_source != RuleSource::LoopGuard
                                && udp_policy_block_reason_for_payload(
                                    &protection,
                                    &dns,
                                    dst.port(),
                                    proxied,
                                    Some(s.is_quic),
                                )
                                .is_some())
                        })
                        .map(|(&dst, _)| dst)
                        .collect();
                    for dst in blocked_eif {
                        if let Some(sub) = subflows.remove(&dst) {
                            sub.flow.close();
                            purge_subflow_mappings(dst, &mut real_to_fake, &mut domain_to_fake);
                        }
                    }
                    last_policy_ptrs = Some((
                        Arc::clone(&snapshot),
                        Arc::clone(&protection),
                        Arc::clone(&dns),
                    ));
                }

                if let Some(sub) = subflows.get_mut(&reply_src) {
                    if sub.flow.is_aborted() {
                        if let Some(removed) = subflows.remove(&reply_src) {
                            removed.flow.close();
                            purge_subflow_mappings(reply_src, &mut real_to_fake, &mut domain_to_fake);
                        }
                        continue;
                    }
                    sub.last_active = now;
                    ever_replied = true;
                    let payload_len = payload.len() as u64;
                    if !cfg.reply.send_udp(reply_src, cfg.app_src, payload).await {
                        break;
                    }
                    sub.flow.add_bytes(0, payload_len);
                    deadline.as_mut().reset(tokio::time::Instant::now() + idle);
                    continue;
                }

                // Full-Cone EIF: inbound datagram from an external peer we have
                // not directly sent to yet. Drop stale synthetic FakeIPs and
                // enforce Block / UDP policy rules strictly before delivering.
                if crate::dns::current().is_some_and(|svc| {
                    !matches!(svc.classify(reply_src.ip()), crate::dns::FakeLookup::NotFake)
                }) {
                    continue;
                }
                if dns.bypass_lan_multicast && is_multicast_or_link_local(reply_src.ip()) {
                    continue;
                }
                let owner = (cfg.pid, cfg.process_name.as_str(), cfg.process_path.as_str());
                let outcome = preview_flow_target(
                    &dns,
                    &snapshot,
                    &cfg.ctx.loop_guard,
                    owner,
                    None,
                    reply_src,
                    TransportProtocol::Udp,
                );
                if matches!(
                    outcome.action,
                    RuleAction::Block | RuleAction::AdaptiveGroup { .. }
                ) {
                    continue;
                }
                let is_eif_quic = looks_like_quic_packet(payload);
                if outcome.rule_source != RuleSource::LoopGuard
                    && udp_policy_block_reason_for_payload(
                        &protection,
                        &dns,
                        reply_src.port(),
                        proxied,
                        Some(is_eif_quic),
                    )
                    .is_some()
                {
                    continue;
                }

                ever_replied = true;
                let payload_len = payload.len() as u64;
                if !cfg.reply.send_udp(reply_src, cfg.app_src, payload).await {
                    break;
                }
                if subflows.len() < MAX_SUBFLOWS_PER_TRANSPORT {
                    let record = build_record_for_target(
                        EngineMode::Tun,
                        "tun-client",
                        cfg.pid,
                        &cfg.process_name,
                        &cfg.process_path,
                        TransportProtocol::Udp,
                        cfg.app_src,
                        None,
                        reply_src,
                        &outcome,
                        cfg.nic.as_deref(),
                    );
                    let flow = cfg.ctx.telemetry.begin_flow(
                        record,
                        outcome.eval_ns,
                        &cfg.action,
                        protection.handle_direct_connections,
                    );
                    flow.add_bytes(0, payload_len);
                    let name = NameProbe::off();
                    subflows.insert(
                        reply_src,
                        SubflowEntry {
                            flow,
                            _alive: None,
                            name,
                            last_active: now,
                            target_domain: None,
                            named: false,
                            is_fake_ip: false,
                            is_quic: is_eif_quic,
                            direct_dst: None,
                            resolved_target: None,
                            socks5_hdr: None,
                            registered_direct_tuple: false,
                            eif_created: true,
                        },
                    );
                    had_subflow = true;
                } else if let Some(primary) = subflows.values().max_by_key(|s| s.last_active) {
                    primary.flow.add_bytes(0, payload_len);
                }
                deadline.as_mut().reset(tokio::time::Instant::now() + idle);
            }
        }
    }

    // Drain any final queued flows and ensure every FlowGuard finishes cleanly.
    rx.close();
    while let Ok(cmd) = rx.try_recv() {
        if let EimCommand::Send(pkt) = cmd {
            if let Some(flow) = pkt.flow {
                flow.close();
            }
        }
    }
    let mut failed_one = false;
    for (_, sub) in subflows.drain() {
        if let Some(reason) = fatal_reason.filter(|_| !ever_replied && !failed_one) {
            sub.flow.fail_with(reason);
            failed_one = true;
        } else {
            sub.flow.close();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tun::stack::tests_support::make_test_context;
    use proxyfilter_core::{ProxyGroup, RoutingRule};

    /// A TUN UDP flow whose rule picks a chain goes through every hop.
    #[tokio::test]
    async fn a_tun_udp_flow_reaches_its_destination_through_a_chain() {
        let (ctx, counts) = crate::udp_chain::tests::chain_ctx().await;
        let echo = crate::udp_chain::tests::echo().await;
        let route = ctx
            .rules
            .snapshot()
            .lookup_route_for("ch", TransportProtocol::Udp)
            .unwrap();
        let app_src: SocketAddr = "127.0.0.1:40000".parse().unwrap();
        let (reply_tx, mut replies) = mpsc::channel(4);
        let mut handle = spawn_eim_transport(
            &tokio::runtime::Handle::current(),
            EimTransportConfig {
                ctx: Arc::clone(&ctx),
                app_src,
                outbound: UdpOutboundKey::Proxy {
                    node_id: "ch".into(),
                    via_nic: None,
                    endpoint_sig: route_endpoint_signature(&route),
                },
                action: RuleAction::Proxy("ch".into()),
                node: Some(route),
                nic: None,
                nic_missing_policy: NicMissingPolicy::default(),
                guard: OutboundGuard::None,
                pid: 0,
                process_name: "test".into(),
                process_path: String::new(),
                idle_timeout: Duration::from_secs(10),
                reply: EimReplySink::Datagram(reply_tx),
                initial_dst: echo,
            },
        );
        let record = build_record_for_target(
            EngineMode::Tun,
            "tun-client",
            0,
            "test",
            "",
            TransportProtocol::Udp,
            app_src,
            None,
            echo,
            &preview_flow_target(
                &ctx.dns_cfg.load_full(),
                &ctx.rules.snapshot(),
                &ctx.loop_guard,
                (0, "test", ""),
                None,
                echo,
                TransportProtocol::Udp,
            ),
            None,
        );
        let flow = ctx
            .telemetry
            .begin_flow(record, 0, &RuleAction::Proxy("ch".into()), false);
        let (alive, alive_guard) = SubflowAlive::new();
        handle
            .try_send(EimOutboundPacket {
                orig_dst: echo,
                target_domain: None,
                named: false,
                is_fake_ip: false,
                payload: b"ping".to_vec(),
                flow: Some(flow),
                alive: Some(alive_guard),
                effective_mtu: 1500,
            })
            .map_err(|_| "full")
            .expect("queued");
        assert!(alive.is_alive());
        let reply = tokio::time::timeout(Duration::from_secs(5), replies.recv())
            .await
            .expect("an answer through the chain")
            .unwrap();
        assert_eq!(reply.src, echo);
        assert_eq!(reply.payload, b"ping");
        for count in counts {
            assert_eq!(count.load(std::sync::atomic::Ordering::SeqCst), 1);
        }
    }

    fn make_node(
        id: &str,
        host: &str,
        port: u16,
        healthy: bool,
        latency_ms: Option<u32>,
    ) -> ProxyNode {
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
            supports_udp: true,
            bind_nic_id: None,
            dns: Vec::new(),
            tags: Vec::new(),
            latency_ms,
            healthy,
        }
    }

    #[test]
    fn endpoint_signature_ignores_volatile_probe_fields_and_tracks_connection_fields() {
        let a = make_node("n1", "proxy.example", 1080, true, Some(40));
        let mut b = make_node("n1", "PROXY.EXAMPLE", 1080, false, Some(250));
        b.name = "renamed".into();
        b.tags = vec!["game".into()];
        assert_eq!(proxy_endpoint_signature(&a), proxy_endpoint_signature(&b));

        let mut c = a.clone();
        c.port = 1081;
        assert_ne!(proxy_endpoint_signature(&a), proxy_endpoint_signature(&c));

        let mut d = a.clone();
        d.password = Some("secret".into());
        assert_ne!(proxy_endpoint_signature(&a), proxy_endpoint_signature(&d));
    }

    #[test]
    fn sticky_load_balance_fingerprint_stays_valid_while_bound_node_is_healthy_and_unchanged() {
        let n1 = make_node("n1", "198.51.100.1", 1080, true, Some(30));
        let n2 = make_node("n2", "198.51.100.2", 1080, true, Some(35));
        let grp = ProxyGroup {
            id: "lb".into(),
            name: "LB".into(),
            strategy: ProxyGroupStrategy::LoadBalance,
            members: vec!["n1".into(), "n2".into()],
            ..Default::default()
        };
        let rule = RoutingRule {
            id: "r1".into(),
            name: "game".into(),
            enabled: true,
            action: RuleAction::Proxy("lb".into()),
            ..Default::default()
        };

        let ctx = make_test_context(RuleAction::Direct, DnsAndLeakConfig::default(), false);
        ctx.rules.hot_reload_with_policy(
            vec![rule.clone()],
            vec![n1.clone(), n2.clone()],
            vec![grp.clone()],
            RuleAction::Direct,
            Default::default(),
        );

        let snap = ctx.rules.snapshot();
        let prot = ctx.protection.load_full();
        let dns = ctx.dns_cfg.load_full();
        let dst: SocketAddr = "203.0.113.10:19132".parse().unwrap();

        // Simulate a session bound to `n2` (second member of the LoadBalance group).
        let mut bound_fp =
            compute_udp_fingerprint(&ctx, &snap, &prot, &dns, (0, "", ""), None, None, dst, None);
        assert_eq!(bound_fp.stored_group_id.as_deref(), Some("lb"));
        bound_fp.action = RuleAction::Proxy("n2".into());
        bound_fp.outbound_key = Some(UdpOutboundKey::Proxy {
            node_id: "n2".into(),
            via_nic: None,
            endpoint_sig: proxy_endpoint_signature(&n2),
        });

        // Reload with updated latencies only: preview() returns n1, but n2 stays valid!
        let n1_v2 = make_node("n1", "198.51.100.1", 1080, true, Some(20));
        let n2_v2 = make_node("n2", "198.51.100.2", 1080, true, Some(45));
        ctx.rules.hot_reload_with_policy(
            vec![rule.clone()],
            vec![n1_v2.clone(), n2_v2],
            vec![grp.clone()],
            RuleAction::Direct,
            Default::default(),
        );
        let snap2 = ctx.rules.snapshot();
        let new_fp = compute_udp_fingerprint(
            &ctx,
            &snap2,
            &prot,
            &dns,
            (0, "", ""),
            None,
            None,
            dst,
            None,
        );
        assert!(fingerprint_still_valid(
            &bound_fp,
            &new_fp,
            &snap2,
            TransportProtocol::Udp
        ));

        // Mark n2 unhealthy while n1 is healthy -> bound n2 session must be invalidated.
        let n2_dead = make_node("n2", "198.51.100.2", 1080, false, Some(2500));
        ctx.rules.hot_reload_with_policy(
            vec![rule.clone()],
            vec![n1_v2.clone(), n2_dead],
            vec![grp.clone()],
            RuleAction::Direct,
            Default::default(),
        );
        let snap3 = ctx.rules.snapshot();
        let new_fp3 = compute_udp_fingerprint(
            &ctx,
            &snap3,
            &prot,
            &dns,
            (0, "", ""),
            None,
            None,
            dst,
            None,
        );
        assert!(!fingerprint_still_valid(
            &bound_fp,
            &new_fp3,
            &snap3,
            TransportProtocol::Udp
        ));

        // Change n2 port -> endpoint_sig changes -> must be invalidated.
        let n2_moved = make_node("n2", "198.51.100.2", 2080, true, Some(40));
        ctx.rules.hot_reload_with_policy(
            vec![rule],
            vec![n1_v2, n2_moved],
            vec![grp],
            RuleAction::Direct,
            Default::default(),
        );
        let snap4 = ctx.rules.snapshot();
        let new_fp4 = compute_udp_fingerprint(
            &ctx,
            &snap4,
            &prot,
            &dns,
            (0, "", ""),
            None,
            None,
            dst,
            None,
        );
        assert!(!fingerprint_still_valid(
            &bound_fp,
            &new_fp4,
            &snap4,
            TransportProtocol::Udp
        ));
    }

    #[test]
    fn direct_wan_rebuild_triggers_on_addr_not_avail_and_three_unreachables() {
        let mut streak = 0u32;
        let net_unreach = std::io::Error::from(std::io::ErrorKind::NetworkUnreachable);
        let host_unreach = std::io::Error::from(std::io::ErrorKind::HostUnreachable);
        let addr_na = std::io::Error::from(std::io::ErrorKind::AddrNotAvailable);

        assert!(!should_rebuild_direct_wan(&net_unreach, &mut streak));
        assert_eq!(streak, 1);
        assert!(!should_rebuild_direct_wan(&host_unreach, &mut streak));
        assert_eq!(streak, 2);
        assert!(should_rebuild_direct_wan(&net_unreach, &mut streak));
        assert_eq!(streak, 0);

        assert!(!should_rebuild_direct_wan(&net_unreach, &mut streak));
        assert_eq!(streak, 1);
        // WSAEADDRNOTAVAIL / AddrNotAvailable rebuilds immediately and resets streak.
        assert!(should_rebuild_direct_wan(&addr_na, &mut streak));
        assert_eq!(streak, 0);

        #[cfg(windows)]
        {
            assert!(should_rebuild_direct_wan(
                &std::io::Error::from_raw_os_error(10049),
                &mut streak
            ));
            for _ in 0..2 {
                assert!(!should_rebuild_direct_wan(
                    &std::io::Error::from_raw_os_error(10051),
                    &mut streak
                ));
            }
            assert!(should_rebuild_direct_wan(
                &std::io::Error::from_raw_os_error(10065),
                &mut streak
            ));
        }
    }

    #[test]
    fn direct_slot_selection_splits_bypass_and_wan_without_hijacking_direct_nic() {
        let loopback: IpAddr = "127.0.0.1".parse().unwrap();
        let wan_ip: IpAddr = "8.8.8.8".parse().unwrap();
        let guard = OutboundGuard::WindowsUnicastIf { v4: 9, v6: None };

        assert!(use_bypass_slot(&RuleAction::Direct, guard, loopback));
        assert!(!use_bypass_slot(
            &RuleAction::DirectNic("eth0".into()),
            guard,
            loopback
        ));
        assert_eq!(
            wan_probe_dst("198.18.0.2:1234".parse().unwrap()).ip(),
            wan_ip
        );
        assert!(wan_probe_dst("[fd00::2]:1234".parse().unwrap()).is_ipv6());
        assert_eq!(bypass_guard(guard), OutboundGuard::None);
        assert_eq!(
            bypass_guard(OutboundGuard::FwMark(0x1898)),
            OutboundGuard::FwMark(0x1898)
        );
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn direct_dual_socket_splits_loopback_bypass_and_wan_and_rebuilds_on_gen_bump() {
        let Ok(live_opt) = std::panic::catch_unwind(|| {
            crate::tun::windows_egress::discover_live_default(
                windows::Win32::Networking::WinSock::AF_INET,
                0,
                0,
            )
        }) else {
            return;
        };
        let Some(live) = live_opt else {
            return;
        };
        let _reg = crate::tun::windows_egress::EgressRegistration::register(0, 0, live, None);
        let guard = OutboundGuard::WindowsUnicastIf {
            v4: live.if_index,
            v6: None,
        };
        let ctx = make_test_context(RuleAction::Direct, DnsAndLeakConfig::default(), false);
        let (reply_tx, mut reply_rx) = mpsc::channel(8);
        let echo_lo = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let echo_addr = echo_lo.local_addr().unwrap();
        let cfg = EimTransportConfig {
            ctx,
            app_src: "198.18.0.2:41234".parse().unwrap(),
            outbound: UdpOutboundKey::Direct,
            action: RuleAction::Direct,
            node: None,
            nic: None,
            nic_missing_policy: NicMissingPolicy::Block,
            guard,
            pid: 0,
            process_name: "test".into(),
            process_path: String::new(),
            idle_timeout: Duration::from_secs(5),
            reply: EimReplySink::Datagram(reply_tx),
            initial_dst: echo_addr,
        };

        // Starts with loopback -> lazily opens `bypass`, leaves `wan` unopened.
        let (peer, _ctl) = open_eim_socket(&cfg).await.unwrap();
        let EimPeer::Direct(mut direct) = peer else {
            panic!("expected Direct peer");
        };
        assert!(direct.bypass.is_some(), "loopback must open bypass slot");
        assert!(direct.wan.is_none(), "loopback must not force WAN slot");

        // Opening WAN slot explicitly always binds the physical source IP (never loopback).
        let wan_sock = bind_direct_wan(&cfg).await.unwrap();
        let wan_local = wan_sock.local_addr().unwrap();
        assert_eq!(Some(wan_local.ip()), live.source);
        direct.wan_local = Some(wan_local);
        direct.wan = Some(wan_sock);
        direct.wan_gen = guard.egress_generation();

        // Bump egress generation and verify rebuild refreshes `wan_gen`.
        let old_gen = direct.wan_gen;
        let bumped = crate::tun::windows_egress::bump_egress_generation_for_test();
        assert!(bumped > old_gen);
        let mut subflows = HashMap::new();
        assert!(rebuild_direct_wan(&cfg, &mut direct, &mut subflows).await);
        assert_eq!(direct.wan_gen, bumped);
        assert_eq!(direct.wan_local.map(|a| a.ip()), live.source);

        // Smoke test bypass round-trip concurrently with open WAN socket.
        direct
            .bypass
            .as_ref()
            .unwrap()
            .send_to(b"ping-bypass", echo_addr)
            .await
            .unwrap();
        let mut buf = [0u8; 64];
        let (n, from) = tokio::time::timeout(Duration::from_secs(1), echo_lo.recv_from(&mut buf))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(&buf[..n], b"ping-bypass");
        assert_eq!(from.ip(), IpAddr::V4(Ipv4Addr::LOCALHOST));
        let _ = reply_rx.try_recv();
    }

    #[tokio::test]
    async fn evicted_subflow_marks_alive_false_while_sibling_keeps_transport_open() {
        let echo1 = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let echo2 = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let dst1 = echo1.local_addr().unwrap();
        let dst2 = echo2.local_addr().unwrap();
        let ctx = make_test_context(RuleAction::Direct, DnsAndLeakConfig::default(), false);
        let (reply_tx, mut reply_rx) = mpsc::channel(8);
        let mut handle = spawn_eim_transport(
            &tokio::runtime::Handle::current(),
            EimTransportConfig {
                ctx: Arc::clone(&ctx),
                app_src: "127.0.0.1:42000".parse().unwrap(),
                outbound: UdpOutboundKey::Direct,
                action: RuleAction::Direct,
                node: None,
                nic: None,
                nic_missing_policy: NicMissingPolicy::Block,
                guard: OutboundGuard::None,
                pid: 0,
                process_name: "test".into(),
                process_path: String::new(),
                idle_timeout: Duration::from_secs(10),
                reply: EimReplySink::Datagram(reply_tx),
                initial_dst: dst1,
            },
        );
        let snap = ctx.rules.snapshot();
        let prot = ctx.protection.load_full();
        let dns = ctx.dns_cfg.load_full();
        let mk_flow = |dst: SocketAddr| {
            let outcome = preview_flow_target(
                &dns,
                &snap,
                &ctx.loop_guard,
                (0, "test", ""),
                None,
                dst,
                TransportProtocol::Udp,
            );
            let rec = build_record_for_target(
                EngineMode::Tun,
                "tun-client",
                0,
                "test",
                "",
                TransportProtocol::Udp,
                "127.0.0.1:42000".parse().unwrap(),
                None,
                dst,
                &outcome,
                None,
            );
            ctx.telemetry.begin_flow(rec, 0, &RuleAction::Direct, true)
        };
        let (alive1, guard1) = SubflowAlive::new();
        let (alive2, guard2) = SubflowAlive::new();
        handle
            .try_send(EimOutboundPacket {
                orig_dst: dst1,
                target_domain: None,
                named: false,
                is_fake_ip: false,
                payload: b"one".to_vec(),
                flow: Some(mk_flow(dst1)),
                alive: Some(guard1),
                effective_mtu: 1500,
            })
            .map_err(|_| "send1")
            .unwrap();
        handle
            .try_send(EimOutboundPacket {
                orig_dst: dst2,
                target_domain: None,
                named: false,
                is_fake_ip: false,
                payload: b"two".to_vec(),
                flow: Some(mk_flow(dst2)),
                alive: Some(guard2),
                effective_mtu: 1500,
            })
            .map_err(|_| "send2")
            .unwrap();

        let mut buf = [0u8; 32];
        let (n, from1) = tokio::time::timeout(Duration::from_secs(2), echo1.recv_from(&mut buf))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(&buf[..n], b"one");
        let (n, from2) = tokio::time::timeout(Duration::from_secs(2), echo2.recv_from(&mut buf))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(&buf[..n], b"two");
        assert_eq!(from1, from2, "both subflows must share one EIM socket");

        // Drop dst1 only; transport stays alive for dst2, but alive1 flips false.
        handle.drop_flow(dst1);
        for _ in 0..50 {
            if !alive1.is_alive() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        assert!(!alive1.is_alive(), "evicted subflow must flip alive=false");
        assert!(alive2.is_alive(), "sibling subflow must remain alive");
        assert!(!handle.is_closed(), "shared transport must stay open");

        // Outer UdpSessionEntry must immediately report closed & return payload for reopen.
        let fp = compute_udp_fingerprint(
            &ctx,
            &snap,
            &prot,
            &dns,
            (0, "test", ""),
            None,
            None,
            dst1,
            Some(false),
        );
        let mut entry = crate::tun::stack::UdpSessionEntry {
            channel: crate::tun::stack::UdpSessionChannel::Eim {
                transport_key: EimTransportKey {
                    app_src: "127.0.0.1:42000".parse().unwrap(),
                    outbound: UdpOutboundKey::Direct,
                },
                tx: handle.tx.clone(),
                alive: alive1.clone(),
            },
            owner: (0, "test".into(), String::new()),
            domain: None,
            announced: None,
            fingerprint: fp,
            effective_mtu: 1500,
            is_dns_hijack: false,
            is_quic: false,
            last_active: Instant::now(),
            idle_timeout: Duration::from_secs(10),
        };
        assert!(entry.is_closed());
        assert_eq!(
            entry.try_send(dst1, b"retry".to_vec()),
            Err(b"retry".to_vec())
        );

        // Re-opening dst1 on the same shared transport succeeds cleanly.
        let (reopen_alive, reopen_guard) = SubflowAlive::new();
        handle
            .try_send(EimOutboundPacket {
                orig_dst: dst1,
                target_domain: None,
                named: false,
                is_fake_ip: false,
                payload: b"reopened".to_vec(),
                flow: Some(mk_flow(dst1)),
                alive: Some(reopen_guard),
                effective_mtu: 1500,
            })
            .map_err(|_| "reopen")
            .unwrap();
        let (n, _) = tokio::time::timeout(Duration::from_secs(2), echo1.recv_from(&mut buf))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(&buf[..n], b"reopened");
        assert!(reopen_alive.is_alive());
        let _ = reply_rx.try_recv();
    }

    #[test]
    fn proxied_egress_rebuild_tag_and_no_reply_warning_helpers() {
        let ctx = make_test_context(RuleAction::Direct, DnsAndLeakConfig::default(), false);
        let (reply_tx, _reply_rx) = mpsc::channel(4);
        let base_cfg = |nic: Option<String>, guard: OutboundGuard| EimTransportConfig {
            ctx: Arc::clone(&ctx),
            app_src: "198.18.0.2:41234".parse().unwrap(),
            outbound: UdpOutboundKey::Proxy {
                node_id: "n1".into(),
                via_nic: nic.clone(),
                endpoint_sig: 1,
            },
            action: RuleAction::Proxy("n1".into()),
            node: None,
            nic,
            nic_missing_policy: NicMissingPolicy::Block,
            guard,
            pid: 0,
            process_name: "test".into(),
            process_path: String::new(),
            idle_timeout: Duration::from_secs(5),
            reply: EimReplySink::Datagram(reply_tx.clone()),
            initial_dst: "203.0.113.10:19132".parse().unwrap(),
        };
        let lo_hop: SocketAddr = "127.0.0.1:1080".parse().unwrap();
        let pub_hop: SocketAddr = "203.0.113.50:10822".parse().unwrap();
        assert!(!proxy_uses_dynamic_egress(
            &base_cfg(None, OutboundGuard::None),
            pub_hop
        ));
        #[cfg(windows)]
        {
            let guard = OutboundGuard::WindowsUnicastIf { v4: 1, v6: None };
            assert!(!proxy_uses_dynamic_egress(&base_cfg(None, guard), lo_hop));
            assert!(!proxy_uses_dynamic_egress(
                &base_cfg(Some("{NIC}".into()), guard),
                pub_hop
            ));
            assert!(proxy_uses_dynamic_egress(&base_cfg(None, guard), pub_hop));
        }
        #[cfg(not(windows))]
        let _ = (lo_hop, pub_hop);

        assert_eq!(
            udp_open_tag(
                &anyhow::anyhow!("SOCKS5 upstream refused the request (2)"),
                true
            ),
            "socks5-udp-refused"
        );
        assert_eq!(
            udp_open_tag(&anyhow::anyhow!("SOCKS5 UDP 中继不匹配"), true),
            "socks5-relay-mismatch"
        );
        assert_eq!(
            udp_open_tag(&anyhow::anyhow!("SOCKS5 UDP 中继端口无效"), true),
            "socks5-invalid-port"
        );
        assert_eq!(
            udp_open_tag(
                &anyhow::Error::new(std::io::Error::from(std::io::ErrorKind::ConnectionRefused)),
                true
            ),
            "refused"
        );
        let old = Instant::now() - Duration::from_secs(7);
        assert!(should_warn_proxied_no_reply(false, false, 8, Some(old)));
        assert!(!should_warn_proxied_no_reply(true, false, 8, Some(old)));
        assert!(!should_warn_proxied_no_reply(false, true, 8, Some(old)));
        assert!(!should_warn_proxied_no_reply(false, false, 7, Some(old)));
        assert!(!should_warn_proxied_no_reply(
            false,
            false,
            8,
            Some(Instant::now())
        ));
    }
}
