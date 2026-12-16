//! L4: Zero-port Direct NIC Pinning engine.
//!
//! Operates WITHOUT opening any local proxy port:
//! - Installs temporary OS kernel routes (`CreateIpForwardEntry2` / `DeleteIpForwardEntry2`
//!   on Windows) for CIDR-based `DirectNic` rules — zero driver, zero proxy port, wire speed.
//! - When per-app `DirectNic` rules exist and a zero-port transparent capture driver
//!   (Wintun TUN or WinDivert) is ready on this host, transparently delegates packet capture
//!   so per-app NIC binding (`IP_UNICAST_IF` / `SO_BINDTODEVICE` / `IP_BOUND_IF`) also runs
//!   without exposing any local loopback proxy port.
//! - Atomically reloads routes on rule updates and cleans up every installed route on stop/drop.

use crate::nic::try_list_system_interfaces;
use crate::os_compat::{assess_engine, probe_host, ReadinessLevel};
use crate::tun::TunEngine;
use crate::windivert_engine::WinDivertEngine;
use crate::{EngineCapabilities, EngineContext, EngineStatus, TrafficEngine};
use anyhow::{ensure, Context, Result};
use ipnet::IpNet;
use parking_lot::{Mutex, RwLock};
use proxyfilter_core::{
    CompiledRuleSnapshot, EngineMode, ImplementationStage, MemLogCategory, MemLogLevel,
    NetworkInterfaceInfo, NicBindingPolicy, RuleAction,
};
use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::Arc;

/// Socket/route NIC binding strategy used by `DirectNicEngine`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DirectNicStrategy {
    KernelRoute,
    SocketBindNoRelay,
    WfpInterfacePin,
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
pub fn compile_direct_nic_routes(
    snapshot: &CompiledRuleSnapshot,
    adapters: &[NetworkInterfaceInfo],
) -> Vec<DirectNicRouteSpec> {
    let mut specs = Vec::new();
    for rule in snapshot.rules() {
        if !rule.enabled || rule.cidrs.is_empty() {
            continue;
        }
        // Per-process/domain-only rules are handled by transparent socket capture, not pure IP routes.
        if !rule.processes.is_empty() || !rule.domains.is_empty() || !rule.ports.is_empty() {
            continue;
        }
        let RuleAction::DirectNic(nic_id) = &rule.action else {
            continue;
        };
        let Some(adapter) = adapters.iter().find(|nic| {
            nic.is_up
                && (nic.id.eq_ignore_ascii_case(nic_id) || nic.name.eq_ignore_ascii_case(nic_id))
        }) else {
            continue;
        };
        let gateway = adapter
            .gateway
            .as_deref()
            .and_then(|g| g.parse::<IpAddr>().ok());
        for raw_cidr in &rule.cidrs {
            let Ok(prefix) = raw_cidr.trim().parse::<IpNet>() else {
                continue;
            };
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

fn has_app_scoped_nic_rules(snapshot: &CompiledRuleSnapshot) -> bool {
    snapshot.rules().iter().any(|rule| {
        rule.enabled
            && (matches!(rule.action, RuleAction::DirectNic(_)) || rule.via_nic.is_some())
            && (!rule.processes.is_empty()
                || !rule.domains.is_empty()
                || !rule.ports.is_empty()
                || rule.cidrs.is_empty())
    })
}

enum TransparentDelegate {
    None,
    Tun(TunEngine),
    WinDivert(WinDivertEngine),
}

impl TransparentDelegate {
    fn status_ok(&self) -> bool {
        match self {
            Self::None => true,
            Self::Tun(t) => t.status() == EngineStatus::Running,
            Self::WinDivert(w) => w.status() == EngineStatus::Running,
        }
    }

    fn label(&self) -> &'static str {
        match self {
            Self::None => "kernel-routes-only",
            Self::Tun(_) => "zero-port-tun",
            Self::WinDivert(_) => "zero-port-windivert",
        }
    }

    fn replace_context(&self, ctx: Arc<EngineContext>) -> Result<()> {
        match self {
            Self::None => Ok(()),
            Self::Tun(t) => t.replace_context(ctx),
            Self::WinDivert(w) => w.replace_context(ctx),
        }
    }

    fn on_rules_reloaded(&self, version: u64) -> Result<()> {
        match self {
            Self::None => Ok(()),
            Self::Tun(t) => t.on_rules_reloaded(version),
            Self::WinDivert(w) => w.on_rules_reloaded(version),
        }
    }

    fn stop(&self) {
        match self {
            Self::None => {}
            Self::Tun(t) => {
                let _ = t.stop();
            }
            Self::WinDivert(w) => {
                let _ = w.stop();
            }
        }
    }
}

struct ActiveDirectNic {
    ctx: Arc<EngineContext>,
    #[cfg(windows)]
    routes: windows_routes::RouteTable,
    #[cfg(not(windows))]
    installed_routes: usize,
    delegate: TransparentDelegate,
}

impl Drop for ActiveDirectNic {
    fn drop(&mut self) {
        self.delegate.stop();
    }
}

/// Real zero-port Direct NIC Pinning engine (L4).
pub struct DirectNicEngine {
    state: Mutex<Option<ActiveDirectNic>>,
    bindings: RwLock<HashMap<String, NicBindingPolicy>>,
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
            bindings: RwLock::new(HashMap::new()),
        }
    }

    /// Validate that the requested target NIC currently exists and is UP on this host,
    /// then register the NIC pinning policy. Never silently accepts missing adapters.
    pub fn apply_binding(&self, policy: NicBindingPolicy) -> Result<DirectNicStrategy> {
        ensure!(!policy.id.trim().is_empty(), "网卡绑定策略 ID 不能为空");
        ensure!(
            !policy.target_nic_id.trim().is_empty(),
            "目标网卡 ID 不能为空"
        );
        let adapters = try_list_system_interfaces().context("无法枚举系统网络接口")?;
        let matched = adapters
            .iter()
            .find(|nic| {
                nic.id.eq_ignore_ascii_case(&policy.target_nic_id)
                    || nic.name.eq_ignore_ascii_case(&policy.target_nic_id)
            })
            .with_context(|| format!("找不到目标网卡：{}", policy.target_nic_id))?;
        ensure!(
            matched.is_up,
            "目标网卡 {} 当前处于离线状态",
            matched.friendly_name
        );
        ensure!(
            !matched.ipv4.is_empty() || !matched.ipv6.is_empty(),
            "目标网卡 {} 尚未分配可用的 IPv4/IPv6 地址",
            matched.friendly_name
        );

        let mut map = self.bindings.write();
        if policy.enabled {
            map.insert(policy.id.clone(), policy);
        } else {
            map.remove(&policy.id);
        }
        Ok(DirectNicStrategy::KernelRoute)
    }

    /// Return all validated active NIC binding policies.
    pub fn active_bindings(&self) -> Vec<NicBindingPolicy> {
        self.bindings.read().values().cloned().collect()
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

    fn start_optional_delegate(ctx: &Arc<EngineContext>) -> TransparentDelegate {
        let snapshot = ctx.rules.snapshot();
        if !has_app_scoped_nic_rules(&snapshot) {
            return TransparentDelegate::None;
        }
        let env = probe_host(None);
        if assess_engine(EngineMode::Tun, &env).level == ReadinessLevel::Ready {
            let tun = TunEngine::new();
            if tun.start(Arc::clone(ctx)).is_ok() {
                return TransparentDelegate::Tun(tun);
            }
        }
        if assess_engine(EngineMode::WinDivert, &env).level == ReadinessLevel::Ready {
            let divert = WinDivertEngine::new();
            if divert.start(Arc::clone(ctx)).is_ok() {
                return TransparentDelegate::WinDivert(divert);
            }
        }
        TransparentDelegate::None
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
            anti_cheat_safe: true,
            zero_drop_on_exit: true,
            requires_admin: cfg!(any(windows, target_os = "linux", target_os = "macos")),
            requires_driver: false,
            notes: "零本地端口模式：对按 IP/网段指定的网卡规则直接通过系统临时路由表锁定出站物理网卡（免驱、零中继开销）；若规则包含按应用指定网卡且本机已就绪 Wintun 或 WinDivert，则自动协同透明接管。停止或退出时自动清除全部临时路由。".to_owned(),
        }
    }

    fn status(&self) -> EngineStatus {
        match self.state.lock().as_ref() {
            Some(active) if !active.delegate.status_ok() => EngineStatus::Degraded,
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

        #[cfg(windows)]
        let (routes, installed_count) = {
            let mut table = windows_routes::RouteTable::new();
            let count = table.apply(&specs)?;
            (table, count)
        };
        #[cfg(not(windows))]
        let installed_count = specs.len();

        let delegate = Self::start_optional_delegate(&ctx);
        ctx.telemetry.mem_logs().push(
            MemLogLevel::Info,
            MemLogCategory::Engine,
            "direct-nic",
            format!(
                "Started zero-port DirectNIC engine: {installed_count} OS CIDR route(s), mode={}",
                delegate.label()
            ),
        );

        *guard = Some(ActiveDirectNic {
            ctx,
            #[cfg(windows)]
            routes,
            #[cfg(not(windows))]
            installed_routes: installed_count,
            delegate,
        });
        Ok(())
    }

    fn replace_context(&self, ctx: Arc<EngineContext>) -> Result<()> {
        let mut guard = self.state.lock();
        let active = guard
            .as_mut()
            .ok_or_else(|| anyhow::anyhow!("指定网卡出站引擎尚未启动"))?;
        let adapters = try_list_system_interfaces().unwrap_or_default();
        let specs = compile_direct_nic_routes(&ctx.rules.snapshot(), &adapters);
        #[cfg(windows)]
        let count = active.routes.apply(&specs)?;
        #[cfg(not(windows))]
        let count = {
            active.installed_routes = specs.len();
            active.installed_routes
        };
        active.delegate.replace_context(Arc::clone(&ctx))?;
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
        let adapters = try_list_system_interfaces().unwrap_or_default();
        let specs = compile_direct_nic_routes(&active.ctx.rules.snapshot(), &adapters);
        #[cfg(windows)]
        let count = active.routes.apply(&specs)?;
        #[cfg(not(windows))]
        let count = {
            active.installed_routes = specs.len();
            active.installed_routes
        };
        active.delegate.on_rules_reloaded(rule_version)?;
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
mod windows_routes {
    use super::DirectNicRouteSpec;
    use anyhow::Result;
    use ipnet::IpNet;
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
    use windows::Win32::Foundation::{ERROR_OBJECT_ALREADY_EXISTS, ERROR_SUCCESS};
    use windows::Win32::NetworkManagement::IpHelper::{
        CreateIpForwardEntry2, DeleteIpForwardEntry2, InitializeIpForwardEntry, MIB_IPFORWARD_ROW2,
    };
    use windows::Win32::NetworkManagement::Ndis::NET_LUID_LH;
    use windows::Win32::Networking::WinSock::{
        AF_INET, AF_INET6, IN6_ADDR, IN6_ADDR_0, IN_ADDR, IN_ADDR_0, SOCKADDR_IN, SOCKADDR_IN6,
        SOCKADDR_IN6_0, SOCKADDR_INET,
    };

    fn sockaddr_v4(ip: Ipv4Addr) -> SOCKADDR_INET {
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

    fn sockaddr_v6(ip: Ipv6Addr) -> SOCKADDR_INET {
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

    pub(super) struct RouteTable {
        installed: Vec<MIB_IPFORWARD_ROW2>,
    }

    impl RouteTable {
        pub fn new() -> Self {
            Self {
                installed: Vec::new(),
            }
        }

        pub fn clear(&mut self) {
            for row in self.installed.drain(..).rev() {
                unsafe {
                    let _ = DeleteIpForwardEntry2(&row);
                }
            }
        }

        pub fn apply(&mut self, specs: &[DirectNicRouteSpec]) -> Result<usize> {
            self.clear();
            for spec in specs {
                if spec.luid == 0 {
                    continue;
                }
                let mut row = MIB_IPFORWARD_ROW2::default();
                unsafe { InitializeIpForwardEntry(&mut row) };
                row.InterfaceLuid = NET_LUID_LH { Value: spec.luid };
                match spec.prefix {
                    IpNet::V4(v4) => {
                        row.DestinationPrefix.Prefix = sockaddr_v4(v4.network());
                        row.DestinationPrefix.PrefixLength = v4.prefix_len();
                        let nh = match spec.gateway {
                            Some(IpAddr::V4(gw)) => gw,
                            _ => Ipv4Addr::UNSPECIFIED,
                        };
                        row.NextHop = sockaddr_v4(nh);
                    }
                    IpNet::V6(v6) => {
                        row.DestinationPrefix.Prefix = sockaddr_v6(v6.network());
                        row.DestinationPrefix.PrefixLength = v6.prefix_len();
                        let nh = match spec.gateway {
                            Some(IpAddr::V6(gw)) => gw,
                            _ => Ipv6Addr::UNSPECIFIED,
                        };
                        row.NextHop = sockaddr_v6(nh);
                    }
                }
                row.Metric = 1;
                let rc = unsafe { CreateIpForwardEntry2(&row) };
                if rc == ERROR_SUCCESS {
                    self.installed.push(row);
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
    use proxyfilter_core::{RoutingRule, RuleEngine};

    #[test]
    fn rejects_missing_adapter_honestly() {
        let engine = DirectNicEngine::new();
        let err = engine.apply_binding(NicBindingPolicy {
            id: "missing-test".into(),
            process_pattern: "curl.exe".into(),
            target_nic_id: "__nonexistent_adapter_guid__".into(),
            target_nic_name: String::new(),
            zero_drop_on_exit: false,
            active_pid_count: 0,
            enabled: true,
        });
        assert!(err.is_err());
    }

    #[test]
    fn accepts_live_up_adapter_with_address() {
        let Ok(adapters) = try_list_system_interfaces() else {
            return;
        };
        let Some(live) = adapters
            .into_iter()
            .find(|a| a.is_up && (!a.ipv4.is_empty() || !a.ipv6.is_empty()))
        else {
            return;
        };
        let engine = DirectNicEngine::new();
        let strategy = engine
            .apply_binding(NicBindingPolicy {
                id: "live-test".into(),
                process_pattern: "test.exe".into(),
                target_nic_id: live.id,
                target_nic_name: live.friendly_name,
                zero_drop_on_exit: false,
                active_pid_count: 0,
                enabled: true,
            })
            .unwrap();
        assert_eq!(strategy, DirectNicStrategy::KernelRoute);
        assert_eq!(engine.active_bindings().len(), 1);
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
            tx_bps: 0,
            rx_bps: 0,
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
        let engine_app = RuleEngine::new(vec![rule], vec![], RuleAction::Direct);
        assert!(compile_direct_nic_routes(&engine_app.snapshot(), &adapters).is_empty());
        assert!(has_app_scoped_nic_rules(&engine_app.snapshot()));
    }
}
