//! A node draft never mutates a profile or publishes synthetic health.
use super::fields::{fresh_id, port, Field};
use super::ProxyFiterApp;
use crate::i18n::nodes as tr;
use crate::problem::Problem;
use gpui_kit::*;
use proxyfiter_core::{ProxyNode, ProxyProtocol};

pub(super) struct NodeDraft {
    original: Option<ProxyNode>,
    pub name: Field,
    pub host: Field,
    pub port: Field,
    pub protocol: ProxyProtocol,
    pub udp: bool,
    pub interface: Option<String>,
}

impl NodeDraft {
    pub(super) fn new(source: Option<ProxyNode>, window: &mut Window, cx: &mut App) -> Self {
        let node = source.as_ref();
        Self {
            name: Field::new(
                node.map(|n| n.name.clone()).unwrap_or_default(),
                tr::name_placeholder,
                window,
                cx,
            ),
            host: Field::new(
                node.map(|n| n.host.clone()).unwrap_or_default(),
                tr::host_placeholder,
                window,
                cx,
            ),
            port: Field::new(
                node.map(|n| n.port.to_string()).unwrap_or_default(),
                || "1–65535",
                window,
                cx,
            ),
            protocol: node.map_or(ProxyProtocol::Socks5, |n| n.protocol),
            udp: node.is_some_and(|n| n.supports_udp),
            interface: node.and_then(|n| n.bind_nic_id.clone()),
            original: source,
        }
    }

    /// Update placeholders in place without resetting user input, focus or IME state.
    pub(in crate::ui) fn refresh_language(&self, window: &mut Window, cx: &mut App) {
        for field in [&self.name, &self.host, &self.port] {
            field.refresh(window, cx);
        }
    }

    fn read(&self, cx: &App) -> anyhow::Result<ProxyNode> {
        let name = self.name.text(cx);
        let host = self.host.text(cx);
        validate_fields(&name, &host, self.protocol)?;
        let mut node = self.original.clone().unwrap_or_else(|| ProxyNode {
            id: fresh_id("node"),
            name: String::new(),
            protocol: self.protocol,
            host: String::new(),
            port: 0,
            username: None,
            password: None,
            supports_udp: false,
            bind_nic_id: None,
            latency_ms: None,
            healthy: false,
            tx_bytes: 0,
            rx_bytes: 0,
        });
        node.name = name;
        node.host = bare_host(&host).to_owned();
        node.port = port(&self.port.text(cx))?;
        node.protocol = self.protocol;
        node.supports_udp = self.protocol == ProxyProtocol::Socks5 && self.udp;
        node.bind_nic_id.clone_from(&self.interface);
        Ok(node)
    }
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
        matches!(protocol, ProxyProtocol::Http | ProxyProtocol::Socks5),
        Problem::new(tr::protocol_error, "PF5003")
    );
    Ok(())
}

impl ProxyFiterApp {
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
        self.apply_async(frame, cfg, tr::saved(), window, cx, |app, ok, _, _| {
            if ok {
                app.node = None;
                app.node_page = 0;
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::{bare_host, validate_fields};
    use crate::i18n::{with_locale, Locale};
    use crate::problem::Problem;
    use proxyfiter_core::ProxyProtocol;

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
    }
}
