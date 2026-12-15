//! Pure helpers for the flow style: the one-sentence condition on each card
//! and the per-node highlight state driven by the last preview result.
use super::super::super::rows::{HostLogic, RuleRow};
use crate::i18n::rules::list as tr;
use proxyfilter_core::TransportProtocol;

/// Highlight state of one flow node for the current preview result.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum NodeMark {
    /// No preview result, or the node sits after the hit: render normally.
    Normal,
    /// Evaluated before the hit (every node when the default action hit):
    /// dimmed and the connector above it reads 「未命中」.
    Dimmed,
    /// The rule the preview matched: enlarged ring plus 「命中」 badge.
    Hit,
}

/// Per-node marks for `positions` (1-based evaluation ranks on this page).
/// `hit_pos` is the matched rule's global rank; `hit_default` means the
/// fallback action matched, so every rule node dims.
pub(super) fn node_marks(
    positions: &[usize],
    hit_pos: Option<usize>,
    hit_default: bool,
) -> Vec<NodeMark> {
    positions
        .iter()
        .map(|&pos| {
            if hit_default {
                NodeMark::Dimmed
            } else {
                match hit_pos {
                    Some(hit) if pos < hit => NodeMark::Dimmed,
                    Some(hit) if pos == hit => NodeMark::Hit,
                    _ => NodeMark::Normal,
                }
            }
        })
        .collect()
}

/// Whether the 「未命中 ↓」 connector label shows after a node: always while
/// no preview result exists, otherwise only along the dimmed fall-through.
pub(super) fn shows_fallthrough(mark: NodeMark, has_hit: bool) -> bool {
    !has_hit || mark == NodeMark::Dimmed
}

/// One-sentence condition for the flow card. `text` mirrors the chip layout
/// so tests and any plain-text fallback stay in sync with the renderer,
/// which uses the same connector helpers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct FlowCondition {
    /// 「所有连接」 when apps/hosts/ports are all absent.
    pub all: bool,
    pub apps: Vec<String>,
    pub hosts: Vec<String>,
    pub ports: Vec<String>,
    /// Parenthesised protocol, e.g. 「（TCP）」; 「（全部）」 for Any.
    pub proto: String,
    /// Legacy AND host semantics: the card shows the 「需同时满足」 warning.
    pub needs_all: bool,
    /// Connector word after the app chips: 「 访问」 with a target,
    /// 「 发起连接」 when the rule only matches processes.
    pub app_connector: String,
    /// 「 的」 links hosts to ports; empty when no ports follow.
    pub host_connector: String,
    /// Plain-text sentence assembled from the same parts.
    pub text: String,
}

/// Build the condition parts for one row; missing matchers drop their whole
/// sentence segment, and all three missing yields 「所有连接」.
pub(super) fn condition(row: &RuleRow) -> FlowCondition {
    let apps = row.apps.clone();
    let hosts: Vec<String> = row.hosts.iter().map(|host| host.text.clone()).collect();
    let ports = row.ports.clone();
    let all = apps.is_empty() && hosts.is_empty() && ports.is_empty();
    let has_target = !hosts.is_empty() || !ports.is_empty();
    let app_connector = if has_target {
        tr::connects_to().to_owned()
    } else {
        tr::sends_on().to_owned()
    };
    let host_connector = if ports.is_empty() {
        String::new()
    } else {
        tr::of_port().to_owned()
    };
    let proto = tr::protocol_suffix(if row.protocol == TransportProtocol::Any {
        tr::all()
    } else {
        row.protocol.label()
    });
    let text = if all {
        if row.protocol == TransportProtocol::Any {
            tr::all_connections_all().to_owned()
        } else {
            tr::all_connections(row.protocol.label())
        }
    } else {
        let mut parts: Vec<String> = Vec::new();
        if !apps.is_empty() {
            parts.push(format!("{}{}", apps.join("; "), app_connector));
        }
        if !hosts.is_empty() {
            parts.push(format!("{}{}", hosts.join("; "), host_connector));
        }
        if !ports.is_empty() {
            parts.push(tr::port_suffix(ports.join("; ")));
        }
        tr::when_then(parts.join(" "), proto.clone())
    };
    FlowCondition {
        all,
        apps,
        hosts,
        ports,
        proto,
        needs_all: row.host_logic == HostLogic::And,
        app_connector,
        host_connector,
        text,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::views::rules::rows::{ActionKind, ActionView, HostItem, HostKind, HostLogic};

    fn row() -> RuleRow {
        RuleRow {
            id: "r1".into(),
            name: "规则".into(),
            enabled: true,
            position: 1,
            priority: 0,
            shadowed_by: None,
            action: ActionView {
                kind: ActionKind::Direct,
                label: "直连".into(),
                udp_label: None,
                udp_kind: None,
                via_nic: false,
                nic_label: None,
            },
            host_logic: HostLogic::None,
            hosts: vec![],
            apps: vec![],
            ports: vec![],
            protocol: TransportProtocol::Any,
            hit_count: 0,
            hit_ratio: 0.,
        }
    }

    fn host(text: &str) -> HostItem {
        HostItem {
            kind: HostKind::Domain,
            is_domain: true,
            text: text.into(),
        }
    }

    #[test]
    fn node_marks_cover_hit_positions_and_default() {
        let page = [3, 4, 5];
        // Hit on this page: before dim, hit marked, after normal.
        assert_eq!(
            node_marks(&page, Some(4), false),
            vec![NodeMark::Dimmed, NodeMark::Hit, NodeMark::Normal]
        );
        // Hit on a previous page: every node here sits after it.
        assert_eq!(node_marks(&page, Some(1), false), vec![NodeMark::Normal; 3]);
        // Hit on a later page: every node here was evaluated and missed.
        assert_eq!(node_marks(&page, Some(9), false), vec![NodeMark::Dimmed; 3]);
        // Default action hit dims every rule node; no result stays normal.
        assert_eq!(node_marks(&page, None, true), vec![NodeMark::Dimmed; 3]);
        assert_eq!(node_marks(&page, None, false), vec![NodeMark::Normal; 3]);
    }

    #[test]
    fn fallthrough_label_follows_the_preview_state() {
        assert!(shows_fallthrough(NodeMark::Normal, false));
        assert!(!shows_fallthrough(NodeMark::Normal, true));
        assert!(shows_fallthrough(NodeMark::Dimmed, true));
        assert!(!shows_fallthrough(NodeMark::Hit, true));
    }

    #[test]
    fn condition_without_matchers_is_all_connections() {
        let cond = condition(&row());
        assert!(cond.all);
        assert_eq!(cond.text, "所有连接（全部）");
        assert!(!cond.needs_all);
        assert_eq!(cond.app_connector, " 发起连接");
    }

    #[test]
    fn condition_combines_apps_hosts_ports_and_protocol() {
        let mut r = row();
        r.apps = vec!["chrome.exe".into()];
        r.hosts = vec![host("example.com"), host("*.cdn.com")];
        r.ports = vec!["443".into()];
        r.protocol = TransportProtocol::Tcp;
        let cond = condition(&r);
        assert!(!cond.all);
        assert_eq!(cond.app_connector, " 访问");
        assert_eq!(cond.host_connector, " 的");
        assert_eq!(cond.proto, "（TCP）");
        assert_eq!(
            cond.text,
            "当 chrome.exe 访问 example.com; *.cdn.com 的 443 端口（TCP）时"
        );
    }

    #[test]
    fn condition_omits_missing_segments() {
        // Apps only: no target, so the verb becomes 「发起连接」.
        let mut r = row();
        r.apps = vec!["game.exe".into()];
        r.protocol = TransportProtocol::Udp;
        let cond = condition(&r);
        assert_eq!(cond.app_connector, " 发起连接");
        assert_eq!(cond.host_connector, "");
        assert_eq!(cond.text, "当 game.exe 发起连接（UDP）时");

        // Ports without hosts or apps.
        let mut r = row();
        r.ports = vec!["53".into()];
        assert_eq!(condition(&r).text, "当 53 端口（全部）时");

        // Hosts without ports drop the possessive.
        let mut r = row();
        r.hosts = vec![host("example.com")];
        let cond = condition(&r);
        assert_eq!(cond.host_connector, "");
        assert_eq!(cond.text, "当 example.com（全部）时");
    }

    #[test]
    fn condition_flags_legacy_and_hosts() {
        let mut r = row();
        r.hosts = vec![host("a.com"), host("b.com")];
        r.host_logic = HostLogic::And;
        let cond = condition(&r);
        assert!(cond.needs_all);
        assert_eq!(cond.text, "当 a.com; b.com（全部）时");
    }
}
