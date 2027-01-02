//! A node draft never mutates a profile or publishes synthetic health.
use super::fields::{fresh_id, port, Field};
use super::ProxyFilterApp;
use crate::i18n::{nodes as tr, upstream_auth as auth_tr};
use crate::problem::Problem;
use gpui_kit::*;
use proxyfilter_core::{
    issue::Issue, ProxyGroup, ProxyGroupStrategy, ProxyNode, ProxyProtocol, ShadowsocksCipher,
};

pub(super) struct NodeDraft {
    original: Option<ProxyNode>,
    pub name: Field,
    pub tags: Field,
    pub host: Field,
    pub port: Field,
    pub username: Field,
    pub password: Field,
    /// IPsec pre-shared key, for L2TP.
    pub psk: Field,
    pub dns: Field,
    /// The advanced section is open.
    pub advanced: bool,
    pub protocol: ProxyProtocol,
    pub cipher: ShadowsocksCipher,
    pub tls_skip_verify: bool,
    pub tls_fragment: bool,
    pub udp: bool,
    pub interface: Option<String>,
}

impl NodeDraft {
    pub(super) fn new(source: Option<ProxyNode>, window: &mut Window, cx: &mut App) -> Self {
        let node = source.as_ref();
        let protocol = node.map_or(ProxyProtocol::Socks5, |n| n.protocol);
        let user_ph = if protocol == ProxyProtocol::Socks4a {
            auth_tr::userid_placeholder
        } else {
            auth_tr::username_placeholder
        };
        let pass_ph = if protocol == ProxyProtocol::Shadowsocks {
            auth_tr::secret_key_placeholder
        } else {
            auth_tr::password_placeholder
        };
        Self {
            name: Field::new(
                node.map(|n| n.name.clone()).unwrap_or_default(),
                tr::name_placeholder,
                window,
                cx,
            ),
            tags: Field::new(
                node.map(|n| n.tags.join("; ")).unwrap_or_default(),
                tr::tags_placeholder,
                window,
                cx,
            ),
            host: Field::new_host(
                node.map(|n| n.host.clone()).unwrap_or_default(),
                tr::host_placeholder,
                window,
                cx,
            ),
            port: Field::new_port(
                node.map(|n| n.port.to_string()).unwrap_or_default(),
                || "1–65535",
                window,
                cx,
            ),
            username: Field::new(
                node.and_then(|n| n.username.clone()).unwrap_or_default(),
                user_ph,
                window,
                cx,
            ),
            password: Field::new_secret(
                node.and_then(|n| n.password.clone()).unwrap_or_default(),
                pass_ph,
                window,
                cx,
            ),
            psk: Field::new_secret(
                node.and_then(|n| n.ipsec_psk.clone()).unwrap_or_default(),
                auth_tr::ipsec_psk_placeholder,
                window,
                cx,
            ),
            dns: Field::new(
                node.map(|n| n.dns.join(", ")).unwrap_or_default(),
                tr::node_dns_placeholder,
                window,
                cx,
            ),
            advanced: node.is_some_and(|n| !n.dns.is_empty()),
            protocol,
            cipher: node
                .and_then(|n| n.cipher)
                .unwrap_or(ShadowsocksCipher::Aes256Gcm),
            tls_skip_verify: node.is_some_and(|n| n.tls_skip_verify),
            tls_fragment: node.is_some_and(|n| n.tls_fragment),
            udp: node.map_or_else(|| protocol.supports_mixed_udp(), |n| n.supports_udp),
            interface: node.and_then(|n| n.bind_nic_id.clone()),
            original: source,
        }
    }

    /// The saved node changed or went away since the editor opened.
    pub(in crate::ui) fn outdated(&self, cfg: &proxyfilter_core::AppConfig) -> bool {
        crate::ui::shell::returns::changed(
            self.original.as_ref(),
            self.editing_id()
                .and_then(|id| cfg.proxies.iter().find(|n| n.id == id)),
        )
    }

    /// ID of the existing node being edited, if any.
    pub(in crate::ui) fn editing_id(&self) -> Option<&str> {
        self.original.as_ref().map(|n| n.id.as_str())
    }

    /// Switch protocol and update protocol-specific defaults and placeholders.
    pub(in crate::ui) fn set_protocol(
        &mut self,
        protocol: ProxyProtocol,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.protocol = protocol;
        if !protocol.uses_tls() {
            self.tls_skip_verify = false;
        }
        if !protocol.supports_tls_fragment() {
            self.tls_fragment = false;
        }
        self.udp = if protocol.supports_mixed_udp() {
            match &self.original {
                Some(n) if n.protocol == protocol => n.supports_udp,
                _ => true,
            }
        } else {
            false
        };
        self.username.set_placeholder(
            if protocol == ProxyProtocol::Socks4a {
                auth_tr::userid_placeholder
            } else {
                auth_tr::username_placeholder
            },
            window,
            cx,
        );
        self.password.set_placeholder(
            if protocol == ProxyProtocol::Shadowsocks {
                auth_tr::secret_key_placeholder
            } else {
                auth_tr::password_placeholder
            },
            window,
            cx,
        );
    }

    /// Update placeholders in place without resetting user input, focus or IME state.
    pub(in crate::ui) fn refresh_language(&self, window: &mut Window, cx: &mut App) {
        for field in [
            &self.name,
            &self.tags,
            &self.host,
            &self.port,
            &self.username,
            &self.password,
            &self.dns,
            &self.psk,
        ] {
            field.refresh(window, cx);
        }
    }

    pub(in crate::ui) fn is_dirty(&self, cx: &App) -> bool {
        let user = self.username.text(cx);
        let pass = self.password.raw_text(cx);
        let eff_user = (self.protocol.supports_username() && !user.is_empty()).then_some(user);
        let eff_pass = (self.protocol.supports_password() && !pass.is_empty()).then_some(pass);
        let eff_cipher = (self.protocol == ProxyProtocol::Shadowsocks).then_some(self.cipher);
        let eff_skip = self.protocol.uses_tls() && self.tls_skip_verify;
        let eff_fragment = self.protocol.supports_tls_fragment() && self.tls_fragment;
        let eff_psk = self.read_psk(cx);
        let eff_tags = proxyfilter_core::parse_tags(&self.tags.text(cx));
        match &self.original {
            Some(node) => {
                self.name.text(cx) != node.name.trim()
                    || eff_tags != node.tags
                    || self.host.text(cx) != node.host.trim()
                    || self.port.text(cx) != node.port.to_string()
                    || self.protocol != node.protocol
                    || eff_user != node.username
                    || eff_pass != node.password
                    || eff_psk != node.ipsec_psk
                    || eff_cipher != node.cipher
                    || eff_skip != node.tls_skip_verify
                    || eff_fragment != node.tls_fragment
                    || (self.protocol.supports_mixed_udp() && self.udp) != node.supports_udp
                    || self.interface != node.bind_nic_id
                    || split_dns(&self.dns.text(cx)) != node.dns
            }
            None => {
                !self.name.text(cx).is_empty()
                    || !eff_tags.is_empty()
                    || !self.host.text(cx).is_empty()
                    || !self.port.text(cx).is_empty()
                    || eff_user.is_some()
                    || eff_pass.is_some()
                    || eff_psk.is_some()
                    || eff_skip
                    || eff_fragment
                    || self.protocol != ProxyProtocol::Socks5
                    || !self.udp
                    || self.interface.is_some()
                    || !self.dns.text(cx).is_empty()
            }
        }
    }

    /// The key typed in, which only an L2TP node keeps.
    fn read_psk(&self, cx: &App) -> Option<String> {
        let psk = self.psk.raw_text(cx);
        (self.protocol == ProxyProtocol::L2tp && !psk.is_empty()).then_some(psk)
    }

    fn read(&self, cx: &App) -> anyhow::Result<ProxyNode> {
        let name = self.name.text(cx);
        let host = self.host.text(cx);
        validate_fields(&name, &host, self.protocol)?;
        let username = self.username.text(cx);
        let password = self.password.raw_text(cx);
        let mut node = self.original.clone().unwrap_or_else(|| ProxyNode {
            ipsec_psk: None,
            id: fresh_id("node"),
            name: String::new(),
            protocol: self.protocol,
            host: String::new(),
            port: 0,
            username: None,
            password: None,
            cipher: None,
            tls_skip_verify: false,
            tls_fragment: false,
            supports_udp: false,
            bind_nic_id: None,
            dns: Vec::new(),
            tags: vec![],
            latency_ms: None,
            healthy: false,
        });
        node.name = name;
        let tags = proxyfilter_core::parse_tags(&self.tags.text(cx));
        anyhow::ensure!(
            proxyfilter_core::valid_tags(&tags),
            Problem::new(tr::tags_error, "PF5008")
        );
        node.tags = tags;
        node.host = bare_host(&host).to_owned();
        node.port = port(&self.port.text(cx))?;
        node.protocol = self.protocol;
        node.username =
            (self.protocol.supports_username() && !username.is_empty()).then_some(username);
        node.password =
            (self.protocol.supports_password() && !password.is_empty()).then_some(password);
        node.cipher = (self.protocol == ProxyProtocol::Shadowsocks).then_some(self.cipher);
        node.ipsec_psk = self.read_psk(cx);
        node.tls_skip_verify = self.protocol.uses_tls() && self.tls_skip_verify;
        node.tls_fragment = self.protocol.supports_tls_fragment() && self.tls_fragment;
        node.supports_udp = self.protocol.supports_mixed_udp() && self.udp;
        node.bind_nic_id.clone_from(&self.interface);
        node.dns = split_dns(&self.dns.text(cx));
        anyhow::ensure!(
            valid_dns(&node.dns),
            Problem::new(tr::node_dns_error, "PF5009")
        );
        match node.auth_issue() {
            None => Ok(node),
            Some(Issue::Credentials) => Err(Problem::new(auth_tr::auth_error, "PF5004").into()),
            Some(Issue::ProxyCipher) => Err(Problem::new(auth_tr::cipher_error, "PF5006").into()),
            Some(Issue::ProxyTls) => {
                Err(Problem::new(auth_tr::tls_skip_verify_warning, "PF5007").into())
            }
            Some(_) => Err(Problem::new(auth_tr::auth_error, "PF5004").into()),
        }
    }
}

fn split_dns(text: &str) -> Vec<String> {
    text.split([',', ';', ' ', '\n', '\t'])
        .filter(|item| !item.is_empty())
        .map(str::to_owned)
        .collect()
}

fn valid_dns(servers: &[String]) -> bool {
    servers.len() <= proxyfilter_core::MAX_NODE_DNS
        && servers
            .iter()
            .all(|s| proxyfilter_core::parse_dns_upstream(s).is_some_and(|s| s.is_usable()))
}

// Keep profile and routing validation in core. Just identify common draft
// errors here so neither a credential-shaped input nor an address is echoed.
/// Accept the URI form `[::1]`; the engine expects the bare address.
fn bare_host(host: &str) -> &str {
    host.strip_prefix('[')
        .and_then(|host| host.strip_suffix(']'))
        .unwrap_or(host)
}

fn validate_fields(name: &str, host: &str, protocol: ProxyProtocol) -> anyhow::Result<()> {
    let host = bare_host(host);
    anyhow::ensure!(
        !name.is_empty() && !name.chars().any(char::is_control),
        Problem::new(tr::name_error, "PF5001")
    );
    anyhow::ensure!(
        !host.is_empty()
            && !host.contains(['/', '@', '?', '#'])
            && !host.chars().any(char::is_whitespace)
            && (!host.contains(':') || host.parse::<std::net::Ipv6Addr>().is_ok()),
        Problem::new(tr::host_error, "PF5002")
    );
    anyhow::ensure!(
        protocol.supports_mixed_tcp(),
        Problem::new(tr::protocol_error, "PF5003")
    );
    Ok(())
}

impl ProxyFilterApp {
    pub(super) fn save_node(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let frame = self.frame();
        if !self.allows(frame) {
            return;
        }
        let Some(draft) = &self.node else { return };
        let node = match draft.read(cx) {
            Ok(value) => value,
            Err(err) => return self.problem(&err),
        };
        let editing = draft.original.is_some();
        let mut cfg = self.core.config.read().clone();
        if editing {
            let Some(target) = cfg.proxies.iter_mut().find(|n| n.id == node.id) else {
                return self.problem(&Problem::new(tr::missing_node, "PF5005").into());
            };
            *target = node;
        } else {
            cfg.proxies.insert(0, node);
        }
        self.apply_async(frame, cfg, tr::saved(), window, cx, |app, ok, _| {
            if ok {
                app.node = None;
                app.proxy_scroll
                    .scroll_to_item(0, gpui_kit::ScrollStrategy::Top);
            }
        });
    }

    pub(super) fn save_group(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let frame = self.frame();
        if !self.allows(frame) {
            return;
        }
        let Some(draft) = &self.group else { return };
        let group = match draft.read(cx) {
            Ok(value) => value,
            Err(err) => return self.problem(&err),
        };
        let editing = draft.original.is_some();
        let mut cfg = self.core.config.read().clone();
        if editing {
            let Some(target) = cfg.proxy_groups.iter_mut().find(|g| g.id == group.id) else {
                return self.problem(&Problem::new(tr::missing_node, "PF5005").into());
            };
            *target = group;
        } else {
            cfg.proxy_groups.insert(0, group);
        }
        self.apply_async(frame, cfg, tr::group_saved(), window, cx, |app, ok, _| {
            if ok {
                app.group = None;
            }
        });
    }
}

pub(super) struct GroupDraft {
    pub original: Option<ProxyGroup>,
    pub name: Field,
    pub strategy: ProxyGroupStrategy,
    pub members: Vec<String>,
    pub selected_member: Option<String>,
    pub max_latency: Field,
    pub tolerance: Field,
    pub fallback_direct: bool,
    pub interface: Option<String>,
    pub notes: Field,
}

impl GroupDraft {
    pub(super) fn new(source: Option<ProxyGroup>, window: &mut Window, cx: &mut App) -> Self {
        let grp = source.as_ref();
        Self {
            name: Field::new(
                grp.map(|g| g.name.clone()).unwrap_or_default(),
                tr::group_name,
                window,
                cx,
            ),
            strategy: grp.map_or(ProxyGroupStrategy::Manual, |g| g.strategy),
            members: grp.map(|g| g.members.clone()).unwrap_or_default(),
            selected_member: grp.and_then(|g| g.selected_member.clone()),
            max_latency: Field::new_uint(
                grp.map(|g| g.max_latency_ms.to_string())
                    .unwrap_or_else(|| "2500".to_owned()),
                || "2500",
                9,
                window,
                cx,
            ),
            tolerance: Field::new_uint(
                grp.map(|g| g.tolerance_ms.to_string())
                    .unwrap_or_else(|| "30".to_owned()),
                || "30",
                9,
                window,
                cx,
            ),
            fallback_direct: grp.is_some_and(|g| g.fallback_direct),
            interface: grp.and_then(|g| g.bind_nic_id.clone()),
            notes: Field::new(
                grp.map(|g| g.notes.clone()).unwrap_or_default(),
                tr::group_notes,
                window,
                cx,
            ),
            original: source,
        }
    }

    pub(in crate::ui) fn refresh_language(&self, window: &mut Window, cx: &mut App) {
        for field in [&self.name, &self.max_latency, &self.tolerance, &self.notes] {
            field.refresh(window, cx);
        }
    }

    /// The saved group changed or went away since the editor opened.
    pub(in crate::ui) fn outdated(&self, cfg: &proxyfilter_core::AppConfig) -> bool {
        crate::ui::shell::returns::changed(
            self.original.as_ref(),
            self.original
                .as_ref()
                .and_then(|old| cfg.proxy_groups.iter().find(|g| g.id == old.id)),
        )
    }

    pub(in crate::ui) fn is_dirty(&self, cx: &App) -> bool {
        match &self.original {
            Some(grp) => {
                self.name.text(cx) != grp.name.trim()
                    || self.strategy != grp.strategy
                    || self.members != grp.members
                    || self.selected_member != grp.selected_member
                    || self.max_latency.text(cx) != grp.max_latency_ms.to_string()
                    || self.tolerance.text(cx) != grp.tolerance_ms.to_string()
                    || self.fallback_direct != grp.fallback_direct
                    || self.interface != grp.bind_nic_id
                    || self.notes.text(cx) != grp.notes.trim()
            }
            None => {
                !self.name.text(cx).is_empty()
                    || self.strategy != ProxyGroupStrategy::Manual
                    || !self.members.is_empty()
                    || self.selected_member.is_some()
                    || self.max_latency.text(cx) != "2500"
                    || self.tolerance.text(cx) != "30"
                    || self.fallback_direct
                    || self.interface.is_some()
                    || !self.notes.text(cx).is_empty()
            }
        }
    }

    fn read(&self, cx: &App) -> anyhow::Result<ProxyGroup> {
        let name = self.name.text(cx);
        anyhow::ensure!(
            !name.is_empty() && !name.chars().any(char::is_control),
            Problem::new(tr::name_error, "PF5011")
        );
        anyhow::ensure!(
            !self.members.is_empty(),
            Problem::new(tr::group_empty_err, "PF5012")
        );
        let (max_latency_ms, tolerance_ms) =
            parse_group_timing(&self.max_latency.text(cx), &self.tolerance.text(cx))?;
        let selected_member = self
            .selected_member
            .as_ref()
            .filter(|s| self.members.contains(s))
            .cloned()
            .or_else(|| self.members.first().cloned());
        let mut group = self.original.clone().unwrap_or_else(|| ProxyGroup {
            id: fresh_id("grp"),
            ..Default::default()
        });
        group.name = name;
        group.strategy = self.strategy;
        group.members.clone_from(&self.members);
        group.selected_member = selected_member;
        group.max_latency_ms = max_latency_ms;
        group.tolerance_ms = tolerance_ms;
        group.fallback_direct = self.fallback_direct;
        group.bind_nic_id.clone_from(&self.interface);
        group.notes = self.notes.text(cx);
        Ok(group)
    }
}

fn parse_group_timing(max_latency: &str, tolerance: &str) -> anyhow::Result<(u32, u32)> {
    let max_latency_ms = max_latency
        .trim()
        .parse::<u32>()
        .ok()
        .filter(|v| *v > 0)
        .ok_or_else(|| Problem::new(tr::max_latency_error, "PF5014"))?;
    let tolerance_ms = tolerance
        .trim()
        .parse::<u32>()
        .ok()
        .ok_or_else(|| Problem::new(tr::tolerance_error, "PF5015"))?;
    Ok((max_latency_ms, tolerance_ms))
}

#[cfg(test)]
mod tests {
    use super::{bare_host, parse_group_timing, validate_fields};
    use crate::i18n::{with_locale, Locale};
    use crate::problem::Problem;
    use proxyfilter_core::ProxyProtocol;

    #[test]
    fn draft_problems_retranslate_without_echoing_values() {
        let address = "user:private@127.0.0.1";
        let err = validate_fields("local", address, ProxyProtocol::Socks5).unwrap_err();
        let problem = Problem::from_error(&err);
        assert_eq!(problem.code(), "PF5002");
        with_locale(Locale::Zh, || assert!(problem.text().contains("域名")));
        with_locale(Locale::En, || assert!(problem.text().contains("domain")));
        assert!(!format!("{err:#}").contains(address));
        for value in ["", "http://localhost", "localhost:1234"] {
            assert!(validate_fields("local", value, ProxyProtocol::Http).is_err());
        }
        assert!(validate_fields("", "localhost", ProxyProtocol::Http).is_err());
        assert!(validate_fields("本地", "::1", ProxyProtocol::Socks5).is_ok());
        assert!(validate_fields("本地", "[::1]", ProxyProtocol::Socks5).is_ok());
        assert!(validate_fields("local", "[::1", ProxyProtocol::Socks5).is_err());
        assert_eq!(bare_host("[::1]"), "::1");
        assert_eq!(bare_host("::1"), "::1");
        assert_eq!(bare_host("[::1"), "[::1");
        assert!(validate_fields("local", "localhost", ProxyProtocol::Http).is_ok());
        assert!(validate_fields("local", "localhost", ProxyProtocol::Https).is_ok());
        assert!(validate_fields("local", "localhost", ProxyProtocol::Socks4a).is_ok());
        assert!(validate_fields("local", "localhost", ProxyProtocol::Shadowsocks).is_ok());
    }

    #[test]
    fn group_timing_rejects_invalid_or_non_positive_max_latency() {
        assert_eq!(parse_group_timing("2500", "30").unwrap(), (2500, 30));
        assert_eq!(parse_group_timing(" 1 ", " 0 ").unwrap(), (1, 0));
        for bad in ["", "0", "-10", "abc", "4294967296"] {
            let err = parse_group_timing(bad, "30").unwrap_err();
            assert_eq!(Problem::from_error(&err).code(), "PF5014");
        }
        for bad in ["", "-1", "abc", "4294967296"] {
            let err = parse_group_timing("2500", bad).unwrap_err();
            assert_eq!(Problem::from_error(&err).code(), "PF5015");
        }
    }
}
