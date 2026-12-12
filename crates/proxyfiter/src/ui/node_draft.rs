//! A node draft never mutates a profile or publishes synthetic health.
use super::fields::{fresh_id, port, Field};
use super::ProxyFiterApp;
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
                "节点名称",
                window,
                cx,
            ),
            host: Field::new(
                node.map(|n| n.host.clone()).unwrap_or_default(),
                "域名或 IP，不含协议",
                window,
                cx,
            ),
            port: Field::new(
                node.map(|n| n.port.to_string()).unwrap_or_default(),
                "1–65535",
                window,
                cx,
            ),
            protocol: node.map_or(ProxyProtocol::Socks5, |n| n.protocol),
            udp: node.is_some_and(|n| n.supports_udp),
            interface: node.and_then(|n| n.bind_nic_id.clone()),
            original: source,
        }
    }

    fn read(&self, cx: &App) -> anyhow::Result<ProxyNode> {
        let name = self.name.text(cx);
        let host = self.host.text(cx);
        anyhow::ensure!(!name.is_empty() && !host.is_empty(), "请输入节点名称和地址");
        anyhow::ensure!(
            matches!(self.protocol, ProxyProtocol::Http | ProxyProtocol::Socks5),
            "请选择可用的上游协议"
        );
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
        node.host = host;
        node.port = port(&self.port.text(cx))?;
        node.protocol = self.protocol;
        node.supports_udp = self.protocol == ProxyProtocol::Socks5 && self.udp;
        node.bind_nic_id.clone_from(&self.interface);
        Ok(node)
    }
}

impl ProxyFiterApp {
    pub(super) fn save_node(&mut self, cx: &App) {
        let Some(draft) = &self.node else { return };
        let node = match draft.read(cx) {
            Ok(value) => value,
            Err(err) => return self.error(err),
        };
        let editing = draft.original.is_some();
        let mut cfg = self.core.config.read().clone();
        if editing {
            let Some(target) = cfg.proxies.iter_mut().find(|n| n.id == node.id) else {
                return self.error("原节点已不存在，请取消编辑并重新选择");
            };
            *target = node;
        } else {
            cfg.proxies.insert(0, node);
        }
        if self.apply(cfg, "节点已保存。需要代理的流量请在分流规则中指定此节点。")
        {
            self.node = None;
            self.node_page = 0;
        }
    }
}
