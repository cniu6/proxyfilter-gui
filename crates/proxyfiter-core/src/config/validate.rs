use super::{AppConfig, CURRENT_SCHEMA_VERSION};
use crate::rules::validate_rules;
use crate::EngineMode;
use anyhow::{ensure, Context, Result};
use std::collections::HashSet;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};

fn valid_text(value: &str) -> bool {
    !value.trim().is_empty() && !value.chars().any(char::is_control)
}

fn valid_host(value: &str) -> bool {
    if let Ok(ip) = value.parse::<IpAddr>() {
        return !ip.to_canonical().is_unspecified() && !ip.is_multicast();
    }
    let host = value.strip_suffix('.').unwrap_or(value);
    host.len() <= 253
        && !host.bytes().all(|b| b.is_ascii_digit() || b == b'.')
        && host.split('.').all(|part| {
            (1..=63).contains(&part.len())
                && !part.starts_with('-')
                && !part.ends_with('-')
                && part
                    .chars()
                    .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_'))
        })
}

impl AppConfig {
    /// Summarize structure without exposing endpoint details, paths, or credentials.
    pub fn profile_summary(&self) -> String {
        let pac_notice = match (self.active_engine, self.manual_pac_enabled) {
            (EngineMode::SystemProxyPac, true) => " · 将开放本机 PAC 地址（不改系统代理）",
            (EngineMode::SystemProxyPac, false) => " · 尚未确认，不会启动 PAC",
            _ => "",
        };
        format!(
            "配置 v{} · {}{} · {} 个节点 · {} 条规则（启用 {}） · {} 项网卡绑定",
            self.schema_version,
            self.active_engine.short_name(),
            pac_notice,
            self.proxies.len(),
            self.rules.len(),
            self.rules.iter().filter(|r| r.enabled).count(),
            self.nic_bindings.len()
        )
    }

    pub(crate) fn listener(&self) -> Result<SocketAddr> {
        let addr = if let Some(port) = self.mixed_listen_addr.strip_prefix("localhost:") {
            ensure!(port.bytes().all(|b| b.is_ascii_digit()), "本地监听端口无效");
            SocketAddr::from((
                Ipv4Addr::LOCALHOST,
                port.parse().context("本地监听端口无效")?,
            ))
        } else {
            self.mixed_listen_addr
                .parse()
                .context("本地监听地址需要包含回环 IP 和端口")?
        };
        ensure!(
            addr.ip().is_loopback() && addr.port() > 0 && !self.mixed_listen_addr.contains('%'),
            "仅允许回环地址，端口范围为 1 至 65535"
        );
        Ok(addr)
    }

    /// Validate a migrated profile before saving, publishing or starting a listener.
    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.schema_version == CURRENT_SCHEMA_VERSION,
            "配置版本不兼容，无法应用或覆盖"
        );
        let listener = self.listener()?;
        ensure!(
            valid_text(&self.tun_name) && self.tun_mtu >= 576,
            "TUN 名称或 MTU 无效"
        );
        let detection = &self.advanced_protection.loop_detection;
        ensure!(
            (1..=86400).contains(&detection.burst_window_secs)
                && detection.burst_max_conns_per_target > 0,
            "循环检测窗口需要在 1 至 86400 秒内且阈值大于零"
        );
        ensure!(
            (1..=86400).contains(&self.dns_and_leak.udp_session_timeout_secs),
            "UDP 会话超时需要在 1 至 86400 秒内"
        );
        let encryption = &self.advanced_protection.profile_encryption;
        ensure!(
            !encryption.enabled
                && encryption.verifier_hash.is_none()
                && encryption.salt_hex.is_none(),
            "当前版本不支持加密配置，已拒绝明文读写"
        );
        for endpoint in [
            &self.dns_and_leak.bootstrap_dns,
            &self.dns_and_leak.remote_dns,
        ] {
            ensure!(
                !endpoint.contains(['@', '?', '#']) && !endpoint.chars().any(char::is_control),
                "DNS 地址不得含登录信息、查询参数或控制字符"
            );
        }
        for (i, node) in self.proxies.iter().enumerate() {
            ensure!(
                node.username.is_none() && node.password.is_none(),
                "第 {} 个代理节点含认证信息，当前版本不支持安全存储或导出凭据",
                i + 1
            );
            ensure!(
                valid_text(&node.name) && valid_host(&node.host) && node.port > 0,
                "第 {} 个代理节点的名称、地址或端口无效",
                i + 1
            );
            ensure!(
                !node.supports_udp || node.protocol.supports_udp(),
                "第 {} 个节点的协议不支持 UDP",
                i + 1
            );
            ensure!(
                node.bind_nic_id.as_deref().is_none_or(valid_text),
                "第 {} 个节点的网卡 ID 无效",
                i + 1
            );
            let self_host = node
                .host
                .trim_end_matches('.')
                .eq_ignore_ascii_case("localhost")
                || node
                    .host
                    .parse::<IpAddr>()
                    .is_ok_and(|ip| ip.to_canonical() == listener.ip());
            ensure!(
                listener.port() != node.port || !self_host,
                "第 {} 个代理节点指向本地监听端口",
                i + 1
            );
        }
        if let Some(id) = &self.active_profile {
            ensure!(crate::profiles::valid_profile_id(id), "活动档案 ID 无效");
        }
        let mut ids = HashSet::new();
        for (i, binding) in self.nic_bindings.iter().enumerate() {
            ensure!(
                valid_text(&binding.id)
                    && ids.insert(&binding.id)
                    && valid_text(&binding.process_pattern)
                    && valid_text(&binding.target_nic_id),
                "第 {} 项网卡绑定无效或 ID 重复",
                i + 1
            );
        }
        validate_rules(&self.rules, &self.proxies, &self.default_action)
    }
}
