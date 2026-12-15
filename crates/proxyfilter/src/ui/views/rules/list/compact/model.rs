//! Pure text helpers for compact rows: the one-line `应用 → 主机:端口 · 协议`
//! summary and the bounded rule name. Plain strings keep truncation testable
//! without a window.
use super::super::super::rows::RuleRow;
use crate::i18n::rules::list as tr;
use proxyfilter_core::TransportProtocol;

/// Items shown per summary segment before the rest folds into 「+N」.
const SUMMARY_ITEMS: usize = 2;
/// Per-item character cap inside the summary; the cell truncates further.
const ITEM_CHARS: usize = 16;
/// Rule names longer than this collapse to 21 chars plus 「…」.
const NAME_CHARS: usize = 22;

/// `cap` chars max, with 「…」 replacing the last char on overflow.
fn cap_text(text: &str, cap: usize) -> String {
    if text.chars().count() <= cap {
        return text.to_owned();
    }
    let mut out: String = text.chars().take(cap.saturating_sub(1)).collect();
    out.push('…');
    out
}

/// `a;b` for up to `cap` items, `a;b;+N` beyond that, 「任意」 when empty.
fn join_cap(items: &[String], cap: usize) -> String {
    if items.is_empty() {
        return tr::any().to_owned();
    }
    let shown: Vec<String> = items
        .iter()
        .take(cap)
        .map(|item| cap_text(item, ITEM_CHARS))
        .collect();
    let hidden = items.len().saturating_sub(cap);
    if hidden > 0 {
        format!("{};+{hidden}", shown.join(";"))
    } else {
        shown.join(";")
    }
}

/// `应用 → 主机:端口 · 协议`; every empty condition renders 「任意」.
pub(super) fn summary(row: &RuleRow) -> String {
    let hosts = if row.hosts.is_empty() {
        tr::any().to_owned()
    } else {
        join_cap(
            &row.hosts
                .iter()
                .map(|host| host.text.clone())
                .collect::<Vec<_>>(),
            SUMMARY_ITEMS,
        )
    };
    let proto = if row.protocol == TransportProtocol::Any {
        tr::all().to_owned()
    } else {
        row.protocol.label().to_owned()
    };
    format!(
        "{} → {}:{} · {}",
        join_cap(&row.apps, SUMMARY_ITEMS),
        hosts,
        join_cap(&row.ports, SUMMARY_ITEMS),
        proto
    )
}

/// Rule name bounded to `NAME_CHARS` characters; overflow gets 「…」.
pub(super) fn display_name(name: &str) -> String {
    cap_text(name, NAME_CHARS)
}

/// Action text for the compact label column: label plus UDP/nic suffixes,
/// already joined so the cell only has to truncate.
pub(super) fn action_text(row: &RuleRow) -> String {
    let mut text = row.action.label.clone();
    if let Some(udp) = &row.action.udp_label {
        text.push_str(tr::sep());
        text.push_str(udp);
    }
    if let Some(nic) = &row.action.nic_label {
        text.push_str(tr::sep_via());
        text.push_str(nic);
    }
    text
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
                kind: ActionKind::Proxy,
                label: "代理 · 家宽".into(),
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

    #[test]
    fn summary_marks_empty_conditions_as_any() {
        assert_eq!(summary(&row()), "任意 → 任意:任意 · 全部");
    }

    #[test]
    fn summary_joins_values_and_folds_overflow() {
        let mut r = row();
        r.apps = vec!["a".into(), "b".into(), "c".into()];
        r.hosts = vec![
            HostItem {
                kind: HostKind::Domain,
                is_domain: true,
                text: "example.com".into(),
            },
            HostItem {
                kind: HostKind::Ip,
                is_domain: false,
                text: "::1".into(),
            },
        ];
        r.ports = vec!["443".into()];
        r.protocol = TransportProtocol::Tcp;
        assert_eq!(summary(&r), "a;b;+1 → example.com;::1:443 · TCP");
    }

    #[test]
    fn summary_keeps_ipv6_and_overlong_values_readable() {
        let mut r = row();
        r.hosts = vec![HostItem {
            kind: HostKind::Ip,
            is_domain: false,
            text: "2001:db8::1".into(),
        }];
        r.apps = vec!["x".repeat(40)];
        let text = summary(&r);
        assert!(text.contains("2001:db8::1"));
        assert!(text.contains('…'));
        assert!(text.chars().count() < 120);
    }

    #[test]
    fn display_name_bounds_to_22_chars() {
        assert_eq!(display_name("短名"), "短名");
        let long = "名".repeat(30);
        let out = display_name(&long);
        assert_eq!(out.chars().count(), 22);
        assert!(out.ends_with('…'));
    }

    #[test]
    fn action_text_appends_udp_and_nic_details() {
        let mut r = row();
        assert_eq!(action_text(&r), "代理 · 家宽");
        r.action.udp_label = Some("UDP: 阻断".into());
        r.action.nic_label = Some("以太网".into());
        assert_eq!(action_text(&r), "代理 · 家宽 · UDP: 阻断 · 经 以太网");
    }
}
