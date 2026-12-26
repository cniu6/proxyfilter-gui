use super::{AppConfig, CURRENT_SCHEMA_VERSION};
use crate::issue::{Issue, Position};
use crate::rules::validate_routing_with_chains;
use anyhow::{ensure, Context, Result};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};

fn valid_text(value: &str) -> bool {
    !value.trim().is_empty() && !value.chars().any(char::is_control)
}

fn valid_host(value: &str) -> bool {
    // Some import formats keep IPv6 literals in brackets. Accept that spelling
    // only when the brackets contain a real IP, so a malformed pair cannot fall
    // through to the hostname grammar as a bogus domain.
    if let Some(inner) = value.strip_prefix('[').and_then(|v| v.strip_suffix(']')) {
        return inner
            .parse::<IpAddr>()
            .is_ok_and(|ip| !ip.to_canonical().is_unspecified() && !ip.is_multicast());
    }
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
        format!(
            "配置 v{} · {} · {} 个节点 · {} 个代理组 · {} 条规则（启用 {}）",
            self.schema_version,
            self.active_engine.short_name(),
            self.proxies.len(),
            self.proxy_groups.len(),
            self.rules.len(),
            self.rules.iter().filter(|r| r.enabled).count(),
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
            (1..=CURRENT_SCHEMA_VERSION).contains(&self.schema_version),
            Issue::IncompatibleProfile
        );
        ensure!(
            self.schema_version >= 5 || (!self.tun_ipv6 && self.proxy_ports.is_empty()),
            Issue::IncompatibleProfile
        );
        ensure!(
            self.latency_test_url
                .as_deref()
                .is_none_or(|url| url.is_empty() || crate::LatencyTarget::parse(url).is_some()),
            Issue::InvalidLatencyUrl
        );
        let listener = self.listener()?;
        self.validate_ports(listener)?;
        if let Some(auth) = &self.mixed_auth {
            auth.validate()?;
        }
        ensure!(!self.tun_ipv6 || self.tun_mtu >= 1280, Issue::Ipv6Mtu);
        ensure!(
            valid_text(&self.tun_name)
                && self.tun_mtu >= crate::tun_tuning::TUN_MTU_MIN
                && self.tun_mtu <= crate::tun_tuning::TUN_MTU_MAX
                && self.advanced_protection.tun_buffer.is_valid(),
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
        self.dns_and_leak.server.validate()?;
        ensure!(
            crate::protection::FLOW_LIMIT_RANGE
                .contains(&self.advanced_protection.max_concurrent_flows),
            Issue::FlowLimit
        );
        for (i, node) in self.proxies.iter().enumerate() {
            if let Some(issue) = node.auth_issue() {
                return Err(issue.at(Position::Node(i + 1)));
            }
            ensure!(
                valid_text(&node.name) && valid_host(&node.host) && node.port > 0,
                Issue::ProxyEndpoint.at(Position::Node(i + 1))
            );
            ensure!(
                !node.supports_udp || node.protocol.supports_udp(),
                Issue::ProxyUdp.at(Position::Node(i + 1))
            );
            ensure!(
                node.bind_nic_id
                    .as_deref()
                    .is_none_or(crate::nic_set::valid_nic_binding),
                Issue::ProxyInterface.at(Position::Node(i + 1))
            );
            ensure!(
                node.dns.len() <= crate::MAX_NODE_DNS,
                Issue::InvalidFields.at(Position::Node(i + 1))
            );
            for raw_dns in &node.dns {
                let upstream = crate::parse_dns_upstream(raw_dns)
                    .filter(crate::DnsUpstream::is_usable)
                    .ok_or_else(|| Issue::InvalidFields.at(Position::Node(i + 1)))?;
                ensure!(
                    !self.dns_and_leak.server.is_self_listener(&upstream),
                    Issue::ProxyLoop.at(Position::Node(i + 1))
                );
                ensure!(
                    !self.dns_and_leak.server.is_in_fake_pool(&upstream),
                    Issue::InvalidFields.at(Position::Node(i + 1))
                );
            }
            ensure!(
                crate::model::valid_tags(&node.tags),
                Issue::InvalidFields.at(Position::Node(i + 1))
            );
            let host = crate::model::bare_ip_host(&node.host);
            let self_host = host.trim_end_matches('.').eq_ignore_ascii_case("localhost")
                || host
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
        validate_routing_with_chains(
            &self.rules,
            &self.proxies,
            &self.proxy_groups,
            &self.proxy_chains,
            &self.default_action,
        )
    }
}
