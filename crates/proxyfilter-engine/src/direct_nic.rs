//! L4: Cross-platform socket-level Direct NIC Pinning engine.
//!
//! Binds outbound TCP/UDP sockets directly to selected OS network interfaces:
//! - Windows: `IP_UNICAST_IF` / `IPV6_UNICAST_IF` + preferred source IP bind
//! - Linux: `SO_BINDTODEVICE` + source IP bind
//! - macOS: `IP_BOUND_IF` / `IPV6_BOUND_IF` + source IP bind
//!
//! Runs a loopback mixed/SOCKS5/HTTP ingress worker under `EngineMode::DirectNic`
//! and validates live host network interfaces before accepting policies or starting.

use crate::mixed::LoopbackRunner;
use crate::nic::try_list_system_interfaces;
use crate::{EngineCapabilities, EngineContext, EngineStatus, TrafficEngine};
use anyhow::{ensure, Context, Result};
use parking_lot::RwLock;
use proxyfilter_core::{EngineMode, ImplementationStage, NicBindingPolicy};
use std::collections::HashMap;
use std::sync::Arc;

/// Socket-level NIC binding strategy used by `DirectNicEngine`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DirectNicStrategy {
    KernelRoute,
    SocketBindNoRelay,
    WfpInterfacePin,
}

/// Real socket-level outbound NIC pinning engine (L4).
pub struct DirectNicEngine {
    runner: LoopbackRunner,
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
            runner: LoopbackRunner::new(EngineMode::DirectNic),
            bindings: RwLock::new(HashMap::new()),
        }
    }

    /// Validate that the requested target NIC currently exists and is UP on this host,
    /// then register the socket-level pinning policy. Never silently accepts missing adapters.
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
        Ok(DirectNicStrategy::SocketBindNoRelay)
    }

    /// Return all validated active NIC binding policies.
    pub fn active_bindings(&self) -> Vec<NicBindingPolicy> {
        self.bindings.read().values().cloned().collect()
    }

    fn verify_host_adapters() -> Result<()> {
        let adapters = try_list_system_interfaces().context("当前平台无法枚举可用网络接口")?;
        let has_active = adapters
            .iter()
            .any(|nic| nic.is_up && (!nic.ipv4.is_empty() || !nic.ipv6.is_empty()));
        ensure!(has_active, "未检测到处于连接状态的活动网络接口");
        Ok(())
    }
}

impl TrafficEngine for DirectNicEngine {
    fn mode(&self) -> EngineMode {
        self.runner.mode()
    }

    fn name(&self) -> &'static str {
        "套接字级直连网卡绑定 (IP_UNICAST_IF / SO_BINDTODEVICE)"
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
            zero_drop_on_exit: false,
            requires_admin: cfg!(target_os = "linux"),
            requires_driver: false,
            notes: "真实套接字级出站网卡绑定：Windows 使用 IP_UNICAST_IF/IPV6_UNICAST_IF，Linux 使用 SO_BINDTODEVICE，macOS 使用 IP_BOUND_IF/IPV6_BOUND_IF。不修改系统路由表，按规则中的 DirectNic / via_nic 锁定出站物理网卡。".to_owned(),
        }
    }

    fn status(&self) -> EngineStatus {
        self.runner.status()
    }

    fn prepare(&self, ctx: Arc<EngineContext>) -> Result<()> {
        Self::verify_host_adapters()?;
        self.runner.prepare(ctx)
    }

    fn start(&self, ctx: Arc<EngineContext>) -> Result<()> {
        Self::verify_host_adapters()?;
        self.runner.start(ctx)
    }

    fn replace_context(&self, ctx: Arc<EngineContext>) -> Result<()> {
        self.runner.replace_context(ctx)
    }

    fn stop(&self) -> Result<()> {
        self.runner.stop()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert_eq!(strategy, DirectNicStrategy::SocketBindNoRelay);
        assert_eq!(engine.active_bindings().len(), 1);
    }
}
