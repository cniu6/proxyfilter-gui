use super::{AppConfig, CURRENT_SCHEMA_VERSION};
use crate::issue::{Issue, Position};
use crate::rules::validate_routing;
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
            "配置 v{} · {}{} · {} 个节点 · {} 个代理组 · {} 条规则（启用 {}） · {} 项网卡绑定",
            self.schema_version,
            self.active_engine.short_name(),
            pac_notice,
            self.proxies.len(),
            self.proxy_groups.len(),
            self.rules.len(),
            self.rules.iter().filter(|r| r.enabled).count(),
            self.nic_bindings.len()
        )
    }

    pub(crate) fn listener(&self) -> Result<SocketAddr> {
        let addr = if let Some(port) = self.mixed_listen_addr.strip_prefix("localhost:") {
            ensure!(
                port.bytes().all(|b| b.is_ascii_digit()),
                Issue::ListenerPort
            );
            SocketAddr::from((
                Ipv4Addr::LOCALHOST,
                port.parse().context(Issue::ListenerPort)?,
            ))
        } else {
            self.mixed_listen_addr
                .parse()
                .context(Issue::ListenerAddress)?
        };
        ensure!(
            addr.ip().is_loopback() && addr.port() > 0 && !self.mixed_listen_addr.contains('%'),
            Issue::LoopbackOnly
        );
        Ok(addr)
    }

    /// Validate a migrated profile before saving, publishing or starting a listener.
    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.schema_version == CURRENT_SCHEMA_VERSION,
            Issue::IncompatibleProfile
        );
        let listener = self.listener()?;
        ensure!(
            valid_text(&self.tun_name) && self.tun_mtu >= 576,
            Issue::InvalidTun
        );
        let detection = &self.advanced_protection.loop_detection;
        ensure!(
            (1..=86400).contains(&detection.burst_window_secs)
                && detection.burst_max_conns_per_target > 0,
            Issue::LoopThreshold
        );
        ensure!(
            (1..=86400).contains(&self.dns_and_leak.udp_session_timeout_secs),
            Issue::DatagramTimeout
        );
        let encryption = &self.advanced_protection.profile_encryption;
        ensure!(
            !encryption.enabled
                && encryption.verifier_hash.is_none()
                && encryption.salt_hex.is_none(),
            Issue::EncryptedProfile
        );
        for endpoint in [
            &self.dns_and_leak.bootstrap_dns,
            &self.dns_and_leak.remote_dns,
        ] {
            ensure!(
                !endpoint.contains(['@', '?', '#']) && !endpoint.chars().any(char::is_control),
                Issue::ResolverAddress
            );
        }
        for (i, node) in self.proxies.iter().enumerate() {
            ensure!(
                node.username.is_none() && node.password.is_none(),
                Issue::Credentials.at(Position::Node(i + 1))
            );
            ensure!(
                valid_text(&node.name) && valid_host(&node.host) && node.port > 0,
                Issue::ProxyEndpoint.at(Position::Node(i + 1))
            );
            ensure!(
                !node.supports_udp || node.protocol.supports_udp(),
                Issue::ProxyUdp.at(Position::Node(i + 1))
            );
            ensure!(
                node.bind_nic_id.as_deref().is_none_or(valid_text),
                Issue::ProxyInterface.at(Position::Node(i + 1))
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
                Issue::ProxyLoop.at(Position::Node(i + 1))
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
                Issue::Binding.at(Position::Binding(i + 1))
            );
        }
        for (k, v) in &self.extensions {
            ensure!(
                valid_text(k) && !v.chars().any(char::is_control),
                Issue::InvalidFields
            );
        }
        validate_routing(
            &self.rules,
            &self.proxies,
            &self.proxy_groups,
            &self.default_action,
        )
    }
}
