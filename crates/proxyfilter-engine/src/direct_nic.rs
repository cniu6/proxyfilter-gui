//! L4: Zero-port Direct NIC Pinning engine.
//!
//! Operates WITHOUT opening any local proxy port:
//! - Installs temporary OS kernel routes for CIDR-based `DirectNic` rules
//!   (`CreateIpForwardEntry2` on Windows, `ip route` on Linux, `route` on macOS)
//!   — zero driver, zero proxy port, wire speed. Only routes this engine added
//!   are removed again.
//! - Rules a route cannot express (per app, domain, port, proxy, block) are
//!   captured by WinDivert on Windows, eBPF or nftables on Linux and pf on
//!   macOS, so NIC binding (`IP_UNICAST_IF` / `SO_BINDTODEVICE` / `IP_BOUND_IF`)
//!   also runs for them. This engine never creates a virtual adapter: TUN is a
//!   separate engine the person picks themselves.
//! - Atomically reloads routes on rule updates and cleans up every installed route on stop/drop.

use crate::nic::try_list_system_interfaces;
use crate::os_compat::{
    assess_engine, probe_host, EngineReadiness, HostEnvironment, ReadinessLevel,
};
use crate::windivert_engine::WinDivertEngine;
use crate::{EngineCapabilities, EngineContext, EngineStatus, TrafficEngine};
use anyhow::{ensure, Context, Result};
use ipnet::IpNet;
use parking_lot::Mutex;
use proxyfilter_core::{
    issue::Issue, CompiledRuleSnapshot, EngineMode, ImplementationStage, MemLogCategory,
    MemLogLevel, NetworkInterfaceInfo, NicMissingPolicy, RoutingRule, RuleAction,
};
use std::net::IpAddr;
use std::sync::Arc;

#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(crate) mod unix_routes;
#[cfg(any(target_os = "linux", target_os = "macos"))]
use unix_routes::RouteTable;
#[cfg(windows)]
pub(crate) use windows_routes::undo_saved as undo_saved_windows_routes;
#[cfg(windows)]
use windows_routes::RouteTable;

/// Platforms without a route backend keep no routes; readiness already
/// reports them as unsupported, so the engine never starts there.
#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
struct RouteTable;

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
impl RouteTable {
    fn new() -> Self {
        Self
    }
    fn apply(&mut self, _specs: &[DirectNicRouteSpec]) -> Result<usize> {
        Ok(0)
    }
}

/// One compiled zero-port kernel route entry for a CIDR-based `DirectNic` rule.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirectNicRouteSpec {
    pub rule_id: String,
    pub nic_id: String,
    pub luid: u64,
    pub if_index: u32,
    pub gateway: Option<IpAddr>,
    pub prefix: IpNet,
}

/// Pure compiler translating enabled CIDR-based `DirectNic` rules into concrete OS routes.
/// Rules that a route cannot express are left to the relay, see [`needs_delegate`].
pub fn compile_direct_nic_routes(
    snapshot: &CompiledRuleSnapshot,
    adapters: &[NetworkInterfaceInfo],
) -> Vec<DirectNicRouteSpec> {
    let rules = snapshot.reachable_rules();
    let mut specs = Vec::new();
    for (index, rule) in rules.iter().enumerate() {
        let RuleAction::DirectNic(nic_id) = &rule.action else {
            continue;
        };
        if !rule.enabled || needs_capture(rule) || has_exception_above(&rules, index) {
            continue;
        }
        let Some(adapter) = usable_adapter(adapters, nic_id) else {
            continue;
        };
        let gateway = adapter
            .gateway
            .as_deref()
            .and_then(|g| g.parse::<IpAddr>().ok());
        for prefix in proxyfilter_core::rule_networks(rule) {
            if prefix.prefix_len() == 0 {
                continue;
            }
            specs.push(DirectNicRouteSpec {
                rule_id: rule.id.clone(),
                nic_id: adapter.id.clone(),
                luid: adapter.luid,
                if_index: adapter.if_index,
                gateway,
                prefix,
            });
        }
    }
    specs
}

fn usable_adapter<'a>(
    adapters: &'a [NetworkInterfaceInfo],
    nic_id: &str,
) -> Option<&'a NetworkInterfaceInfo> {
    proxyfilter_core::nic_members(nic_id)
        .into_iter()
        .find_map(|id| {
            adapters.iter().find(|nic| {
                nic.is_up && (nic.id.eq_ignore_ascii_case(id) || nic.name.eq_ignore_ascii_case(id))
            })
        })
}

/// Whether a rule asks for more than its addresses, which a route cannot tell apart.
fn needs_capture(rule: &RoutingRule) -> bool {
    let nets = proxyfilter_core::rule_networks(rule);
    !rule.processes.is_empty()
        || !rule.domains.is_empty()
        || !rule.ports.is_empty()
        || rule.cidrs.is_empty()
        || nets.is_empty()
        || nets.iter().any(|p| p.prefix_len() == 0)
        || rule.protocol != proxyfilter_core::TransportProtocol::Any
        // Several adapters are chosen per connection; a route names only one.
        || matches!(&rule.action, RuleAction::DirectNic(id) if proxyfilter_core::nic_strategy(id).is_some())
        || rule.udp_action.as_ref().is_some_and(|a| *a != rule.action)
}

/// Whether a rule above `rules[index]` decides some of the same addresses
/// differently. A route would apply first and skip that rule.
fn has_exception_above(rules: &[&RoutingRule], index: usize) -> bool {
    let rule = rules[index];
    let nets = proxyfilter_core::rule_networks(rule);
    rules[..index].iter().filter(|r| r.enabled).any(|above| {
        let same = above.action == rule.action
            && above.udp_action.as_ref().is_none_or(|a| *a == rule.action);
        let by_name = above.match_any_host && !above.domains.is_empty();
        !same
            && (above.cidrs.is_empty()
                || by_name
                || proxyfilter_core::rule_networks(above)
                    .iter()
                    .any(|a| nets.iter().any(|b| a.contains(b) || b.contains(a))))
    })
}

/// Whether an enabled address-only NIC rule cannot become a route after all.
fn route_falls_short(
    rules: &[&RoutingRule],
    index: usize,
    adapters: &[NetworkInterfaceInfo],
) -> bool {
    let rule = rules[index];
    let RuleAction::DirectNic(nic_id) = &rule.action else {
        return false;
    };
    rule.udp_action.as_ref().is_some_and(|a| *a != rule.action)
        || has_exception_above(rules, index)
        // Without its NIC there is no route, and the traffic would leave
        // through the default one although the rule says to block it.
        || (rule.nic_missing_policy == NicMissingPolicy::Block
            && usable_adapter(adapters, nic_id).is_none())
}

/// Whether some rule can only be kept by capturing traffic.
fn needs_delegate(snapshot: &CompiledRuleSnapshot, adapters: &[NetworkInterfaceInfo]) -> bool {
    let rules = snapshot.reachable_rules();
    has_relay_only_rules(snapshot, adapters)
        || rules.iter().any(|rule| {
            rule.enabled && matches!(rule.action, RuleAction::DirectNic(_)) && needs_capture(rule)
        })
}

/// Whether an action asks for more than letting the system pick the way out.
fn needs_relay(action: &RuleAction) -> bool {
    !matches!(action, RuleAction::Direct | RuleAction::DirectNic(_))
}

/// Whether some rule cannot be served by routes and the OS independent path
/// alone. Domain match needs the name; `via_nic` applies to proxy upstreams;
/// rule order and a separate UDP action need a decision per flow. Rules that
/// block or proxy, and such a default action, apply in this mode like in every
/// other: leaving them out would send that traffic out directly.
fn has_relay_only_rules(
    snapshot: &CompiledRuleSnapshot,
    adapters: &[NetworkInterfaceInfo],
) -> bool {
    let rules = snapshot.reachable_rules();
    needs_relay(snapshot.fallback_action())
        || rules.iter().enumerate().any(|(index, rule)| {
            rule.enabled
                && (needs_relay(&rule.action)
                    || rule.udp_action.as_ref().is_some_and(needs_relay)
                    || rule.via_nic.is_some()
                    || matches!(rule.udp_action, Some(RuleAction::DirectNic(_)))
                    || (matches!(rule.action, RuleAction::DirectNic(_))
                        && !rule.domains.is_empty())
                    || route_falls_short(&rules, index, adapters))
        })
}

/// Capture engines this mode may borrow, tried in order. None of them creates
/// a virtual adapter.
const DELEGATES: [EngineMode; 4] = [
    EngineMode::WinDivert,
    EngineMode::EbpfRedirect,
    EngineMode::NftRedirect,
    EngineMode::PfRedirect,
];

/// [`assess_engine`], except that the predicted Memory Integrity block does not
/// rule WinDivert out: this mode has no other capture on Windows, so it tries.
fn capture_readiness(mode: EngineMode, env: &HostEnvironment) -> EngineReadiness {
    let mut env = env.clone();
    if mode == EngineMode::WinDivert {
        env.hvci_enabled = None;
    }
    assess_engine(mode, &env)
}

enum TransparentDelegate {
    None,
    WinDivert(Box<WinDivertEngine>),
    /// eBPF or nftables on Linux, pf (TCP only) on macOS.
    Redirect(Arc<dyn TrafficEngine>),
}

impl TransparentDelegate {
    fn status_ok(&self) -> bool {
        match self {
            Self::None => true,
            Self::WinDivert(w) => w.status() == EngineStatus::Running,
            Self::Redirect(r) => r.status() == EngineStatus::Running,
        }
    }

    fn label(&self) -> &'static str {
        match self {
            Self::None => "kernel-routes-only",
            Self::WinDivert(_) => "zero-port-windivert",
            Self::Redirect(r) => match r.mode() {
                EngineMode::EbpfRedirect => "zero-port-ebpf",
                EngineMode::NftRedirect => "zero-port-nftables",
                _ => "zero-port-pf",
            },
        }
    }

    fn replace_context(&self, ctx: Arc<EngineContext>) -> Result<()> {
        match self {
            Self::None => Ok(()),
            Self::WinDivert(w) => w.replace_context(ctx),
            Self::Redirect(r) => r.replace_context(ctx),
        }
    }

    fn on_rules_reloaded(&self, version: u64) -> Result<()> {
        match self {
            Self::None => Ok(()),
            Self::WinDivert(w) => w.on_rules_reloaded(version),
            Self::Redirect(r) => r.on_rules_reloaded(version),
        }
    }

    fn stop(&self) {
        match self {
            Self::None => {}
            Self::WinDivert(w) => {
                let _ = w.stop();
            }
            Self::Redirect(r) => {
                let _ = r.stop();
            }
        }
    }
}

struct ActiveDirectNic {
    ctx: Arc<EngineContext>,
    routes: RouteTable,
    delegate: TransparentDelegate,
    /// Non-relay per-application path; only with `independent_nic_path`.
    independent: Option<crate::independent_nic::runtime::Controller>,
    /// Set if a hot reload of the independent path failed and cleared rules.
    independent_degraded: bool,
}

/// The independent path plans from the rules in the order they are decided.
fn ordered_rules(snapshot: &CompiledRuleSnapshot) -> Vec<RoutingRule> {
    snapshot.reachable_rules().into_iter().cloned().collect()
}

/// Starts the independent path when the setting is on. Failure is fatal for
/// the engine: a rule that promised a NIC must not silently use the default.
fn start_independent(
    snapshot: &CompiledRuleSnapshot,
    adapters: &[NetworkInterfaceInfo],
) -> Result<Option<crate::independent_nic::runtime::Controller>> {
    if !crate::independent_nic::is_enabled() {
        crate::independent_nic::publish_statuses(Vec::new());
        return Ok(None);
    }
    crate::independent_nic::runtime::Controller::start(&ordered_rules(snapshot), adapters)
}

impl Drop for ActiveDirectNic {
    fn drop(&mut self) {
        self.delegate.stop();
    }
}

/// Real zero-port Direct NIC Pinning engine (L4).
pub struct DirectNicEngine {
    state: Mutex<Option<ActiveDirectNic>>,
}

impl Default for DirectNicEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl DirectNicEngine {
    pub fn new() -> Self {
        Self {
            state: Mutex::new(None),
        }
    }

    fn verify_prerequisites() -> Result<Vec<NetworkInterfaceInfo>> {
        let env = probe_host(None);
        let readiness = assess_engine(EngineMode::DirectNic, &env);
        ensure!(
            readiness.level == ReadinessLevel::Ready,
            "指定网卡出站引擎未就绪：{}",
            readiness.reason
        );
        let adapters = try_list_system_interfaces().context("当前平台无法枚举可用网络接口")?;
        let has_active = adapters
            .iter()
            .any(|nic| nic.is_up && (!nic.ipv4.is_empty() || !nic.ipv6.is_empty()));
        ensure!(has_active, "未检测到处于连接状态的活动网络接口");
        Ok(adapters)
    }

    /// Follows the live setting: start, re-plan or stop the independent path.
    fn reload_independent(
        active: &mut ActiveDirectNic,
        snapshot: &CompiledRuleSnapshot,
        adapters: &[NetworkInterfaceInfo],
    ) -> Result<()> {
        let res = if !crate::independent_nic::is_enabled() {
            active.independent = None;
            crate::independent_nic::publish_statuses(Vec::new());
            Ok(())
        } else if let Some(c) = &active.independent {
            c.reload(&ordered_rules(snapshot), adapters)
        } else {
            start_independent(snapshot, adapters).map(|c| {
                active.independent = c;
            })
        };
        active.independent_degraded = res.is_err();
        res
    }

    fn start_optional_delegate(
        ctx: &Arc<EngineContext>,
        adapters: &[NetworkInterfaceInfo],
    ) -> Result<TransparentDelegate> {
        if !needs_delegate(&ctx.rules.snapshot(), adapters) {
            return Ok(TransparentDelegate::None);
        }
        let env = probe_host(None);
        let mut last_err: Option<anyhow::Error> = None;
        let mut not_ready = Vec::new();
        for mode in DELEGATES {
            let readiness = capture_readiness(mode, &env);
            if readiness.level != ReadinessLevel::Ready {
                if readiness.level != ReadinessLevel::UnsupportedOs {
                    not_ready.push(format!("{}: {}", mode.short_name(), readiness.reason));
                }
                continue;
            }
            if mode == EngineMode::WinDivert {
                let divert = WinDivertEngine::despite_memory_integrity();
                match divert.start(Arc::clone(ctx)) {
                    Ok(()) => return Ok(TransparentDelegate::WinDivert(Box::new(divert))),
                    Err(err) => {
                        if assess_engine(mode, &env).level == ReadinessLevel::BlockedByPolicy {
                            ctx.telemetry.mem_logs().push(
                                MemLogLevel::Warn,
                                MemLogCategory::Engine,
                                "direct-nic",
                                "WinDivert 驱动加载失败：这台电脑开着内存完整性，Windows 很可能拦截了它",
                            );
                        }
                        last_err = Some(err);
                    }
                }
            } else if let Ok(engine) = crate::EngineRegistry::with_defaults().try_create(mode) {
                match engine.start(Arc::clone(ctx)) {
                    Ok(()) => {
                        if mode == EngineMode::PfRedirect {
                            ctx.telemetry.mem_logs().push(
                                MemLogLevel::Warn,
                                MemLogCategory::Engine,
                                "direct-nic",
                                "pf 只接管 TCP：UDP（含 QUIC、DNS）和 root 进程按系统默认出站，不受按应用、代理或阻断规则限制",
                            );
                        }
                        return Ok(TransparentDelegate::Redirect(engine));
                    }
                    Err(err) => last_err = Some(err),
                }
            }
        }
        let why = not_ready.join("; ");
        if !why.is_empty() {
            ctx.telemetry.mem_logs().push(
                MemLogLevel::Warn,
                MemLogCategory::Engine,
                "direct-nic",
                format!("No capture engine without a virtual adapter is ready: {why}"),
            );
        }
        let cause = last_err.map_or_else(|| why.clone(), |err| format!("{err:#}"));
        Err(anyhow::Error::new(Issue::NicCapture).context(cause))
    }
}

impl Drop for DirectNicEngine {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

impl TrafficEngine for DirectNicEngine {
    fn mode(&self) -> EngineMode {
        EngineMode::DirectNic
    }

    fn name(&self) -> &'static str {
        "零端口指定网卡出站 (OS 路由绑定 / 透明网卡锁定)"
    }

    fn stage(&self) -> ImplementationStage {
        if cfg!(any(windows, target_os = "linux", target_os = "macos")) {
            ImplementationStage::Real
        } else {
            ImplementationStage::PreRegisteredStub
        }
    }

    fn capabilities(&self) -> EngineCapabilities {
        EngineCapabilities {
            tcp: cfg!(any(windows, target_os = "linux", target_os = "macos")),
            udp: cfg!(any(windows, target_os = "linux", target_os = "macos")),
            process_attribution: cfg!(any(windows, target_os = "linux", target_os = "macos")),
            requires_admin: cfg!(any(windows, target_os = "linux", target_os = "macos")),
            requires_driver: false,
        }
    }

    fn status(&self) -> EngineStatus {
        match self.state.lock().as_ref() {
            Some(active) if active.independent_degraded || !active.delegate.status_ok() => {
                EngineStatus::Degraded
            }
            Some(_) => EngineStatus::Running,
            None => EngineStatus::Stopped,
        }
    }

    fn prepare(&self, _ctx: Arc<EngineContext>) -> Result<()> {
        ensure!(self.state.lock().is_none(), "指定网卡出站引擎已在运行");
        let _ = Self::verify_prerequisites()?;
        Ok(())
    }

    fn start(&self, ctx: Arc<EngineContext>) -> Result<()> {
        let mut guard = self.state.lock();
        ensure!(guard.is_none(), "指定网卡出站引擎已在运行");
        let adapters = Self::verify_prerequisites()?;
        let snapshot = ctx.rules.snapshot();
        let specs = compile_direct_nic_routes(&snapshot, &adapters);

        let mut routes = RouteTable::new();
        let installed_count = routes.apply(&specs)?;

        let independent = match start_independent(&snapshot, &adapters) {
            Ok(c) => c,
            Err(err) => {
                routes.clear();
                return Err(err);
            }
        };
        let delegate = match Self::start_optional_delegate(&ctx, &adapters) {
            Ok(delegate) => delegate,
            // The independent path already serves non-domain per-app rules; a
            // missing relay delegate is only non-fatal when nothing else needs it.
            Err(err)
                if independent
                    .as_ref()
                    .is_some_and(|c| c.is_active() && !c.has_unsupported())
                    && !has_relay_only_rules(&snapshot, &adapters) =>
            {
                tracing::warn!(%err, "DirectNIC relay delegate unavailable; independent path only");
                TransparentDelegate::None
            }
            Err(err) => {
                routes.clear();
                return Err(err);
            }
        };
        let ind_label = if independent.as_ref().is_some_and(|c| c.is_active()) {
            "active"
        } else if independent.is_some() {
            "standby"
        } else {
            "off"
        };
        ctx.telemetry.mem_logs().push(
            MemLogLevel::Info,
            MemLogCategory::Engine,
            "direct-nic",
            format!(
                "Started zero-port DirectNIC engine: {installed_count} OS CIDR route(s), mode={}, independent={ind_label}",
                delegate.label()
            ),
        );

        *guard = Some(ActiveDirectNic {
            ctx,
            routes,
            delegate,
            independent,
            independent_degraded: false,
        });
        Ok(())
    }

    fn replace_context(&self, ctx: Arc<EngineContext>) -> Result<()> {
        let mut guard = self.state.lock();
        let active = guard
            .as_mut()
            .ok_or_else(|| anyhow::anyhow!("指定网卡出站引擎尚未启动"))?;
        let adapters =
            try_list_system_interfaces().context("枚举活动网络接口失败，保留现有路由")?;
        let snapshot = ctx.rules.snapshot();
        let specs = compile_direct_nic_routes(&snapshot, &adapters);
        let count = active.routes.apply(&specs)?;
        Self::reload_independent(active, &snapshot, &adapters)?;
        if matches!(active.delegate, TransparentDelegate::None)
            && needs_delegate(&snapshot, &adapters)
            && (!active
                .independent
                .as_ref()
                .is_some_and(|c| c.is_active() && !c.has_unsupported())
                || has_relay_only_rules(&snapshot, &adapters))
        {
            active.delegate = Self::start_optional_delegate(&ctx, &adapters)?;
        } else {
            active.delegate.replace_context(Arc::clone(&ctx))?;
        }
        active.ctx = ctx;
        active.ctx.telemetry.mem_logs().push(
            MemLogLevel::Info,
            MemLogCategory::Engine,
            "direct-nic",
            format!("Reloaded zero-port DirectNIC routes: {count} active"),
        );
        Ok(())
    }

    fn on_rules_reloaded(&self, rule_version: u64) -> Result<()> {
        let mut guard = self.state.lock();
        let Some(active) = guard.as_mut() else {
            return Ok(());
        };
        let adapters =
            try_list_system_interfaces().context("枚举活动网络接口失败，保留现有路由")?;
        let snapshot = active.ctx.rules.snapshot();
        let specs = compile_direct_nic_routes(&snapshot, &adapters);
        let count = active.routes.apply(&specs)?;
        Self::reload_independent(active, &snapshot, &adapters)?;
        if matches!(active.delegate, TransparentDelegate::None)
            && needs_delegate(&snapshot, &adapters)
            && (!active
                .independent
                .as_ref()
                .is_some_and(|c| c.is_active() && !c.has_unsupported())
                || has_relay_only_rules(&snapshot, &adapters))
        {
            active.delegate = Self::start_optional_delegate(&active.ctx, &adapters)?;
        } else {
            active.delegate.on_rules_reloaded(rule_version)?;
        }
        active.ctx.telemetry.mem_logs().push(
            MemLogLevel::Info,
            MemLogCategory::Engine,
            "direct-nic",
            format!("Hot-reloaded zero-port DirectNIC routes: {count} active"),
        );
        Ok(())
    }

    fn stop(&self) -> Result<()> {
        if let Some(active) = self.state.lock().take() {
            let telemetry = active.ctx.telemetry.clone();
            let label = active.delegate.label();
            drop(active);
            telemetry.mem_logs().push(
                MemLogLevel::Info,
                MemLogCategory::Engine,
                "direct-nic",
                format!(
                    "Stopped zero-port DirectNIC engine ({label}); cleaned up temporary OS routes"
                ),
            );
        }
        Ok(())
    }
}

#[cfg(windows)]
pub(crate) mod windows_routes {
    use super::DirectNicRouteSpec;
    use anyhow::Result;
    use ipnet::IpNet;
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
    use windows::Win32::Foundation::{ERROR_NOT_FOUND, ERROR_OBJECT_ALREADY_EXISTS, ERROR_SUCCESS};
    use windows::Win32::NetworkManagement::IpHelper::{
        CreateIpForwardEntry2, DeleteIpForwardEntry2, InitializeIpForwardEntry, MIB_IPFORWARD_ROW2,
    };
    use windows::Win32::NetworkManagement::Ndis::NET_LUID_LH;
    use windows::Win32::Networking::WinSock::{
        AF_INET, AF_INET6, IN6_ADDR, IN6_ADDR_0, IN_ADDR, IN_ADDR_0, SOCKADDR_IN, SOCKADDR_IN6,
        SOCKADDR_IN6_0, SOCKADDR_INET,
    };

    pub(crate) fn sockaddr_v4(ip: Ipv4Addr) -> SOCKADDR_INET {
        let mut addr = SOCKADDR_INET::default();
        addr.Ipv4 = SOCKADDR_IN {
            sin_family: AF_INET,
            sin_port: 0,
            sin_addr: IN_ADDR {
                S_un: IN_ADDR_0 {
                    S_addr: u32::from_ne_bytes(ip.octets()),
                },
            },
            sin_zero: [0; 8],
        };
        addr
    }

    pub(crate) fn sockaddr_v6(ip: Ipv6Addr) -> SOCKADDR_INET {
        let mut addr = SOCKADDR_INET::default();
        addr.Ipv6 = SOCKADDR_IN6 {
            sin6_family: AF_INET6,
            sin6_port: 0,
            sin6_flowinfo: 0,
            sin6_addr: IN6_ADDR {
                u: IN6_ADDR_0 { Byte: ip.octets() },
            },
            Anonymous: SOCKADDR_IN6_0 { sin6_scope_id: 0 },
        };
        addr
    }

    const SAVED: &str = "directnic-routes";

    /// The route row that `entry` describes, with the key fields a delete matches.
    pub(crate) fn row_of(entry: &crate::leftovers::RouteEntry) -> Option<MIB_IPFORWARD_ROW2> {
        let luid: u64 = entry.nic.parse().ok().filter(|&l| l != 0)?;
        let mut row = MIB_IPFORWARD_ROW2::default();
        unsafe { InitializeIpForwardEntry(&mut row) };
        row.InterfaceLuid = NET_LUID_LH { Value: luid };
        let gw_ip = entry
            .gateway
            .as_deref()
            .and_then(|g| g.split('%').next()?.parse::<IpAddr>().ok());
        match entry.prefix {
            IpNet::V4(v4) => {
                row.DestinationPrefix.Prefix = sockaddr_v4(v4.network());
                row.DestinationPrefix.PrefixLength = v4.prefix_len();
                row.NextHop = sockaddr_v4(match gw_ip {
                    Some(IpAddr::V4(gw)) => gw,
                    _ => Ipv4Addr::UNSPECIFIED,
                });
            }
            IpNet::V6(v6) => {
                row.DestinationPrefix.Prefix = sockaddr_v6(v6.network());
                row.DestinationPrefix.PrefixLength = v6.prefix_len();
                row.NextHop = sockaddr_v6(match gw_ip {
                    Some(IpAddr::V6(gw)) => gw,
                    _ => Ipv6Addr::UNSPECIFIED,
                });
            }
        }
        Some(row)
    }

    /// Delete the routes of list `name` that a previous run never removed.
    /// Entries whose deletion failed for reasons other than absence are kept.
    pub(crate) fn undo_list(name: &str) -> bool {
        let saved = crate::leftovers::routes::load(name);
        if saved.is_empty() {
            return false;
        }
        let mut removed = false;
        let mut remaining = Vec::new();
        for entry in saved {
            if let Some(row) = row_of(&entry) {
                let rc = unsafe { DeleteIpForwardEntry2(&row) };
                if rc == ERROR_SUCCESS {
                    removed = true;
                } else if rc != ERROR_NOT_FOUND {
                    tracing::warn!(
                        prefix = %entry.prefix,
                        code = rc.0,
                        "leftover Windows route kept for retry"
                    );
                    remaining.push(entry);
                }
            }
        }
        crate::leftovers::routes::record(name, &remaining);
        removed
    }

    pub(crate) fn undo_saved() -> bool {
        undo_list(SAVED)
    }

    pub(super) struct RouteTable {
        installed: Vec<MIB_IPFORWARD_ROW2>,
        saved: Vec<crate::leftovers::RouteEntry>,
    }

    impl RouteTable {
        pub fn new() -> Self {
            Self {
                installed: Vec::new(),
                saved: Vec::new(),
            }
        }

        pub fn clear(&mut self) {
            for row in self.installed.drain(..).rev() {
                unsafe {
                    let _ = DeleteIpForwardEntry2(&row);
                }
            }
            self.saved.clear();
            crate::leftovers::routes::record(SAVED, &[]);
        }

        pub fn apply(&mut self, specs: &[DirectNicRouteSpec]) -> Result<usize> {
            self.clear();
            for spec in specs {
                let entry = crate::leftovers::RouteEntry {
                    prefix: spec.prefix,
                    nic: spec.luid.to_string(),
                    gateway: spec.gateway.map(|g| g.to_string()),
                };
                let Some(mut row) = row_of(&entry) else {
                    continue;
                };
                row.Metric = 1;
                let rc = unsafe { CreateIpForwardEntry2(&row) };
                if rc == ERROR_SUCCESS {
                    self.installed.push(row);
                    self.saved.push(entry);
                    crate::leftovers::routes::record(SAVED, &self.saved);
                } else if rc != ERROR_OBJECT_ALREADY_EXISTS {
                    tracing::warn!(
                        rule = %spec.rule_id,
                        prefix = %spec.prefix,
                        code = rc.0,
                        "CreateIpForwardEntry2 failed for DirectNIC route"
                    );
                }
            }
            Ok(self.installed.len())
        }
    }

    impl Drop for RouteTable {
        fn drop(&mut self) {
            self.clear();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proxyfilter_core::RuleEngine;

    #[test]
    fn capture_never_borrows_a_virtual_adapter() {
        assert!(!DELEGATES.contains(&EngineMode::Tun));
        assert!(DELEGATES.contains(&EngineMode::WinDivert));
    }

    #[test]
    fn predicted_memory_integrity_block_is_tried_but_arm64_is_not() {
        let mut env = probe_host(None);
        env.os_family = "windows";
        env.arch = "x86_64";
        env.is_elevated = true;
        env.windows_build = Some(26100);
        env.hvci_enabled = Some(true);
        env.windivert_dll = Some("d/WinDivert.dll".into());
        env.windivert_sys = Some("d/WinDivert64.sys".into());
        let mode = EngineMode::WinDivert;
        assert_eq!(
            assess_engine(mode, &env).level,
            ReadinessLevel::BlockedByPolicy
        );
        assert_eq!(capture_readiness(mode, &env).level, ReadinessLevel::Ready);
        env.arch = "aarch64";
        assert_ne!(capture_readiness(mode, &env).level, ReadinessLevel::Ready);
    }

    #[test]
    fn compiles_cidr_routes_for_up_adapters_without_opening_ports() {
        let adapters = vec![NetworkInterfaceInfo {
            id: "nic-wan2".into(),
            luid: 0x0006_0000_0000_0001,
            if_index: 12,
            name: "Ethernet 2".into(),
            friendly_name: "USB Tether".into(),
            ipv4: vec!["192.168.42.10".into()],
            ipv6: vec![],
            gateway: Some("192.168.42.1".into()),
            mac: None,
            speed_mbps: 1000,
            is_up: true,
            is_physical: true,
        }];
        let mut rule = RoutingRule {
            id: "corp-subnet".into(),
            name: "Corp Subnet".into(),
            enabled: true,
            priority: 100,
            cidrs: vec!["10.20.0.0/16".into()],
            action: RuleAction::DirectNic("nic-wan2".into()),
            ..Default::default()
        };
        let engine = RuleEngine::new(vec![rule.clone()], vec![], RuleAction::Direct);
        let routes = compile_direct_nic_routes(&engine.snapshot(), &adapters);
        assert_eq!(routes.len(), 1);
        assert_eq!(routes[0].nic_id, "nic-wan2");
        assert_eq!(routes[0].luid, 0x0006_0000_0000_0001);
        assert_eq!(routes[0].prefix.to_string(), "10.20.0.0/16");

        // Process-scoped rule is delegated to transparent capture rather than global IP routes.
        rule.processes = vec!["curl.exe".into()];
        let engine_app = RuleEngine::new(vec![rule.clone()], vec![], RuleAction::Direct);
        assert!(compile_direct_nic_routes(&engine_app.snapshot(), &adapters).is_empty());
        assert!(needs_delegate(&engine_app.snapshot(), &adapters));

        // Protocol-scoped CIDR rule must not install an all-protocol IP route.
        rule.processes.clear();
        rule.protocol = proxyfilter_core::TransportProtocol::Tcp;
        let engine_tcp = RuleEngine::new(vec![rule.clone()], vec![], RuleAction::Direct);
        assert!(compile_direct_nic_routes(&engine_tcp.snapshot(), &adapters).is_empty());
        assert!(needs_delegate(&engine_tcp.snapshot(), &adapters));
        assert!(!has_relay_only_rules(&engine_tcp.snapshot(), &adapters));

        // Domain DirectNic rule or proxy via_nic still requires the relay delegate.
        rule.domains = vec!["example.org".into()];
        let engine_dom = RuleEngine::new(vec![rule], vec![], RuleAction::Direct);
        assert!(has_relay_only_rules(&engine_dom.snapshot(), &adapters));
    }

    fn nic_rule(cidr: &str) -> RoutingRule {
        RoutingRule {
            id: cidr.into(),
            name: cidr.into(),
            enabled: true,
            cidrs: vec![cidr.into()],
            action: RuleAction::DirectNic("nic1".into()),
            ..Default::default()
        }
    }

    fn plan(rules: Vec<RoutingRule>, nic_up: bool) -> (Vec<String>, bool) {
        let adapters = [NetworkInterfaceInfo {
            id: "nic1".into(),
            luid: 1,
            if_index: 2,
            name: "nic1".into(),
            friendly_name: "nic1".into(),
            ipv4: vec!["192.0.2.2".into()],
            ipv6: vec![],
            gateway: None,
            mac: None,
            speed_mbps: 0,
            is_up: nic_up,
            is_physical: true,
        }];
        let snapshot = RuleEngine::new(rules, vec![], RuleAction::Direct).snapshot();
        let routes = compile_direct_nic_routes(&snapshot, &adapters);
        let nets = routes.iter().map(|s| s.prefix.to_string()).collect();
        (nets, needs_delegate(&snapshot, &adapters))
    }

    #[test]
    fn single_addresses_ranges_and_wildcards_become_routes() {
        let of = |entry: &str| plan(vec![nic_rule(entry)], true);
        assert_eq!(of("10.0.0.9"), (vec!["10.0.0.9/32".into()], false));
        assert_eq!(of("192.168.*.*"), (vec!["192.168.0.0/16".into()], false));
        assert_eq!(
            of("10.0.0.4-10.0.0.8"),
            (vec!["10.0.0.4/30".into(), "10.0.0.8/32".into()], false)
        );
    }

    #[test]
    fn a_rule_with_an_exception_above_it_is_relayed_not_routed() {
        let direct = |cidr: &str| RoutingRule {
            action: RuleAction::Direct,
            ..nic_rule(cidr)
        };
        let wide = || nic_rule("10.0.0.0/8");
        assert_eq!(
            plan(vec![direct("10.1.2.3"), wide()], true),
            (vec![], true),
            "a route would swallow 10.1.2.3"
        );
        let kept = (vec!["10.0.0.0/8".to_owned()], false);
        assert_eq!(plan(vec![wide(), direct("10.1.2.3")], true), kept);
        assert_eq!(plan(vec![direct("172.16.0.0/12"), wide()], true), kept);
        let app = RoutingRule {
            processes: vec!["curl".into()],
            cidrs: vec![],
            ..direct("0.0.0.0/0")
        };
        assert_eq!(plan(vec![app, wide()], true), (vec![], true));
        let split = RoutingRule {
            udp_action: Some(RuleAction::Block),
            udp_egress: None,
            ..wide()
        };
        assert_eq!(plan(vec![split], true), (vec![], true));
    }

    #[test]
    fn traffic_for_a_missing_nic_is_captured_and_blocked_unless_fallback_is_allowed() {
        assert_eq!(plan(vec![nic_rule("10.0.0.0/8")], false), (vec![], true));
        let relaxed = RoutingRule {
            nic_missing_policy: NicMissingPolicy::FallbackDirect,
            ..nic_rule("10.0.0.0/8")
        };
        assert_eq!(plan(vec![relaxed], false), (vec![], false));
    }

    #[test]
    fn rules_that_block_or_proxy_are_kept_beside_nic_routes() {
        let ports = |action: RuleAction| RoutingRule {
            id: "ports".into(),
            priority: -1,
            cidrs: vec![],
            ports: vec!["7003".into()],
            action,
            ..nic_rule("0.0.0.0/0")
        };
        let nic = || nic_rule("10.0.0.0/8");
        let routes = vec!["10.0.0.0/8".to_owned()];
        assert_eq!(
            plan(vec![nic(), ports(RuleAction::Direct)], true),
            (routes.clone(), false)
        );
        assert_eq!(
            plan(vec![nic(), ports(RuleAction::Block)], true),
            (routes, true)
        );
        let blocking = RuleEngine::new(vec![], vec![], RuleAction::Block).snapshot();
        assert!(needs_delegate(&blocking, &[]), "a blocking default action");
    }

    #[test]
    fn rule_priority_decides_and_not_the_order_in_the_file() {
        let wide = RoutingRule {
            priority: 10,
            ..nic_rule("10.0.0.0/8")
        };
        let exception = RoutingRule {
            priority: 90,
            action: RuleAction::Direct,
            ..nic_rule("10.1.0.0/16")
        };
        assert_eq!(plan(vec![wide, exception], true), (vec![], true));
    }

    #[test]
    fn default_prefix_direct_nic_rules_require_capture_delegate() {
        assert_eq!(
            plan(vec![nic_rule("0.0.0.0/0")], true),
            (vec![], true),
            "0.0.0.0/0 cannot be installed as an OS route and must trigger capture delegate"
        );
        assert_eq!(
            plan(vec![nic_rule("::/0")], true),
            (vec![], true),
            "::/0 cannot be installed as an OS route and must trigger capture delegate"
        );
    }
}
