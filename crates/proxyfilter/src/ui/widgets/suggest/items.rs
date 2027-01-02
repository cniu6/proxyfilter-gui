//! Pure, credential-free suggestion generation, ranking, and match splitting
//! for host/IP and port autocomplete popups.
use crate::i18n::common;
use gpui_kit::SharedString;
use proxyfilter_core::{ProxyNode, ProxyProtocol};
use std::collections::HashSet;
use std::net::Ipv6Addr;

const MAX_EXISTING: usize = 6;
const MAX_TOTAL: usize = 12;

/// Projection of a saved proxy node with credentials intentionally omitted so
/// usernames, passwords, and pre-shared keys can never reach autocomplete UI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SavedNodeHint {
    pub id: String,
    pub name: String,
    pub host: String,
    pub port: u16,
    pub protocol: ProxyProtocol,
    pub tags: Vec<String>,
}

impl SavedNodeHint {
    pub(crate) fn from_proxies(proxies: &[ProxyNode]) -> Vec<Self> {
        proxies
            .iter()
            .map(|n| Self {
                id: n.id.clone(),
                name: n.name.clone(),
                host: n.host.clone(),
                port: n.port,
                protocol: n.protocol,
                tags: n.tags.clone(),
            })
            .collect()
    }
}

/// Visual section for grouping autocomplete rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SuggestionGroup {
    QuickFill,
    ExistingNode,
    Common,
}

/// One selectable completion entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Suggestion {
    pub value: String,
    pub display: Option<SharedString>,
    pub highlight_query: Option<String>,
    pub paired_port: Option<u16>,
    pub paired_protocol: Option<ProxyProtocol>,
    pub paired_nic_id: Option<String>,
    pub badge: Option<SharedString>,
    pub detail: SharedString,
    pub group: SuggestionGroup,
}

/// Extract `(host, port, optional protocol)` from pasted `host:port`,
/// `[ipv6]:port`, or `scheme://host:port/` input without ever accepting
/// userinfo (`@`), query strings, fragments, or whitespace.
pub(crate) fn parse_host_port_hint(raw: &str) -> Option<(String, u16, Option<ProxyProtocol>)> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || matches!(c, '@' | '?' | '#'))
    {
        return None;
    }
    let (proto, rest) = strip_scheme(trimmed);
    let rest = rest.strip_suffix('/').unwrap_or(rest);
    if let Some(after_bracket) = rest.strip_prefix('[') {
        let (addr, port_str) = after_bracket.split_once("]:")?;
        addr.parse::<Ipv6Addr>().ok()?;
        let port = parse_nonzero_port(port_str)?;
        return Some((addr.to_owned(), port, proto));
    }
    let (host, port_str) = rest.split_once(':')?;
    if host.is_empty() || host.contains('/') || port_str.contains(':') {
        return None;
    }
    let port = parse_nonzero_port(port_str)?;
    Some((host.to_owned(), port, proto))
}

fn strip_scheme(input: &str) -> (Option<ProxyProtocol>, &str) {
    let lower = input.to_ascii_lowercase();
    for (prefix, proto) in [
        ("socks5://", ProxyProtocol::Socks5),
        ("socks4a://", ProxyProtocol::Socks4a),
        ("https://", ProxyProtocol::Https),
        ("http://", ProxyProtocol::Http),
    ] {
        if lower.starts_with(prefix) {
            return (Some(proto), &input[prefix.len()..]);
        }
    }
    (None, input)
}

fn parse_nonzero_port(raw: &str) -> Option<u16> {
    raw.parse::<u16>().ok().filter(|p| *p > 0)
}

/// Build adaptive host/IP suggestions combining pasted `host:port` quick-fill,
/// existing saved nodes, common addresses, and trailing-dot domain suffixes.
pub(crate) fn host_suggestions(
    query: &str,
    user_typed: bool,
    nodes: &[SavedNodeHint],
    editing_id: Option<&str>,
) -> Vec<Suggestion> {
    let q = query.trim();
    let q_lower = q.to_ascii_lowercase();
    let mut results = Vec::new();
    if !q.is_empty() {
        if let Some((host, port, proto)) = parse_host_port_hint(q) {
            results.push(Suggestion {
                value: host,
                display: None,
                highlight_query: None,
                paired_port: Some(port),
                paired_protocol: proto,
                paired_nic_id: None,
                badge: proto.map(|p| p.label().into()),
                detail: common::suggest_quick_fill(port).into(),
                group: SuggestionGroup::QuickFill,
            });
        }
    }
    let mut seen_nodes = HashSet::new();
    let mut existing_hosts = HashSet::new();
    let mut ranked_nodes: Vec<(u8, usize, &SavedNodeHint)> = Vec::new();
    for (idx, node) in nodes.iter().enumerate() {
        if editing_id == Some(node.id.as_str())
            && !q.is_empty()
            && node.host.eq_ignore_ascii_case(q)
        {
            continue;
        }
        let host_lower = node.host.to_ascii_lowercase();
        if !seen_nodes.insert((host_lower.clone(), node.port, node.protocol.label())) {
            continue;
        }
        let score = if q.is_empty() || host_lower.starts_with(&q_lower) {
            Some(0)
        } else if host_lower.contains(&q_lower) {
            Some(1)
        } else if node.name.to_lowercase().contains(&q.to_lowercase())
            || node
                .tags
                .iter()
                .any(|t| t.to_lowercase().contains(&q.to_lowercase()))
            || node.port.to_string().contains(&q_lower)
        {
            Some(2)
        } else {
            None
        };
        if let Some(score) = score {
            ranked_nodes.push((score, idx, node));
        }
    }
    ranked_nodes.sort_by_key(|&(score, idx, _)| (score, idx));
    for (_, _, node) in ranked_nodes.into_iter().take(MAX_EXISTING) {
        existing_hosts.insert(node.host.to_ascii_lowercase());
        results.push(Suggestion {
            value: node.host.clone(),
            display: None,
            highlight_query: None,
            paired_port: Some(node.port),
            paired_protocol: None,
            paired_nic_id: None,
            badge: Some(node.protocol.label().into()),
            detail: format!("{} · :{}", node.name, node.port).into(),
            group: SuggestionGroup::ExistingNode,
        });
    }
    type HostHint = (&'static str, fn() -> &'static str);
    let common_hosts: &[HostHint] = &[
        ("127.0.0.1", common::suggest_loopback_v4),
        ("localhost", common::suggest_localhost),
        ("::1", common::suggest_loopback_v6),
        ("192.168.1.1", common::suggest_lan_gateway),
        ("192.168.0.1", common::suggest_lan_gateway),
        ("10.0.0.1", common::suggest_private_net),
        ("172.16.0.1", common::suggest_private_net),
    ];
    let mut ranked_common = Vec::new();
    for (idx, (host, desc)) in common_hosts.iter().copied().enumerate() {
        let host_lower = host.to_ascii_lowercase();
        if existing_hosts.contains(&host_lower) {
            continue;
        }
        let score = if q.is_empty() || host_lower.starts_with(&q_lower) {
            Some(0)
        } else if host_lower.contains(&q_lower) {
            Some(1)
        } else {
            None
        };
        if let Some(score) = score {
            ranked_common.push((score, idx, host, desc));
        }
    }
    ranked_common.sort_by_key(|&(score, idx, _, _)| (score, idx));
    for (_, _, host, desc) in ranked_common {
        results.push(Suggestion {
            value: host.to_owned(),
            display: None,
            highlight_query: None,
            paired_port: None,
            paired_protocol: None,
            paired_nic_id: None,
            badge: None,
            detail: desc().into(),
            group: SuggestionGroup::Common,
        });
    }
    if user_typed && q.ends_with('.') {
        append_domain_completions(&mut results, &q[..q.len() - 1]);
    }
    results.truncate(MAX_TOTAL);
    finalize(results, q, user_typed, || {
        host_suggestions("", false, nodes, editing_id)
    })
}

fn append_domain_completions(results: &mut Vec<Suggestion>, stem: &str) {
    let valid = !stem.is_empty()
        && !stem.starts_with(['-', '.'])
        && !stem.ends_with(['-', '.'])
        && stem
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.'))
        && !stem.chars().all(|c| c.is_ascii_digit() || c == '.');
    if !valid {
        return;
    }
    for tld in ["com", "net", "org", "local"] {
        results.push(Suggestion {
            value: format!("{stem}.{tld}"),
            display: None,
            highlight_query: None,
            paired_port: None,
            paired_protocol: None,
            paired_nic_id: None,
            badge: None,
            detail: common::suggest_domain_suffix().into(),
            group: SuggestionGroup::Common,
        });
    }
}

/// Build adaptive port suggestions prioritizing existing nodes (especially
/// those sharing `current_host`) and ordering common ports for `protocol`.
pub(crate) fn port_suggestions(
    query: &str,
    user_typed: bool,
    protocol: Option<ProxyProtocol>,
    current_host: Option<&str>,
    nodes: &[SavedNodeHint],
) -> Vec<Suggestion> {
    let q = query.trim();
    let host_norm = current_host.map(str::trim).filter(|s| !s.is_empty());
    let mut groups: Vec<(u16, bool, usize, ProxyProtocol, Vec<&str>)> = Vec::new();
    for (idx, node) in nodes.iter().enumerate() {
        let same_host = host_norm.is_some_and(|h| node.host.eq_ignore_ascii_case(h));
        if let Some(entry) = groups.iter_mut().find(|g| g.0 == node.port) {
            entry.1 |= same_host;
            entry.4.push(node.name.as_str());
        } else {
            groups.push((node.port, same_host, idx, node.protocol, vec![&node.name]));
        }
    }
    groups.sort_by_key(|g| (!g.1, g.2));
    let mut results = Vec::new();
    let mut existing_ports = HashSet::new();
    let mut ranked_existing = Vec::new();
    for (pos, (port, _, _, proto, names)) in groups.into_iter().enumerate() {
        let text = port.to_string();
        let score = if q.is_empty() || text.starts_with(q) {
            Some(0)
        } else if text.contains(q) {
            Some(1)
        } else {
            None
        };
        if let Some(score) = score {
            ranked_existing.push((score, pos, port, text, proto, names));
        }
    }
    ranked_existing.sort_by_key(|&(score, pos, ..)| (score, pos));
    for (_, _, port, text, proto, names) in ranked_existing.into_iter().take(MAX_EXISTING) {
        existing_ports.insert(port);
        let detail = match names.as_slice() {
            [a] => (*a).to_owned(),
            [a, b] => format!("{a}, {b}"),
            [a, b, rest @ ..] => format!("{a}, {b} +{}", rest.len()),
            [] => String::new(),
        };
        results.push(Suggestion {
            value: text,
            display: None,
            highlight_query: None,
            paired_port: None,
            paired_protocol: None,
            paired_nic_id: None,
            badge: Some(proto.label().into()),
            detail: detail.into(),
            group: SuggestionGroup::ExistingNode,
        });
    }
    let mut ranked_common = Vec::new();
    for (idx, port) in common_port_order(protocol).into_iter().enumerate() {
        if existing_ports.contains(&port) {
            continue;
        }
        let text = port.to_string();
        let score = if q.is_empty() || text.starts_with(q) {
            Some(0)
        } else if text.contains(q) {
            Some(1)
        } else {
            None
        };
        if let Some(score) = score {
            ranked_common.push((score, idx, port, text));
        }
    }
    ranked_common.sort_by_key(|&(score, idx, _, _)| (score, idx));
    for (_, _, port, text) in ranked_common {
        results.push(Suggestion {
            value: text,
            display: None,
            highlight_query: None,
            paired_port: None,
            paired_protocol: None,
            paired_nic_id: None,
            badge: None,
            detail: port_description(port).into(),
            group: SuggestionGroup::Common,
        });
    }
    results.truncate(MAX_TOTAL);
    finalize(results, q, user_typed, || {
        port_suggestions("", false, protocol, current_host, nodes)
    })
}

pub(super) fn finalize(
    results: Vec<Suggestion>,
    query: &str,
    user_typed: bool,
    fallback: impl FnOnce() -> Vec<Suggestion>,
) -> Vec<Suggestion> {
    let exact_only = results.len() == 1
        && results[0].group != SuggestionGroup::QuickFill
        && results[0]
            .display
            .as_deref()
            .unwrap_or(&results[0].value)
            .eq_ignore_ascii_case(query);
    if user_typed {
        if exact_only {
            Vec::new()
        } else {
            results
        }
    } else if !query.is_empty() && (results.is_empty() || exact_only) {
        fallback()
    } else {
        results
    }
}

fn common_port_order(protocol: Option<ProxyProtocol>) -> [u16; 14] {
    match protocol {
        Some(ProxyProtocol::Http) => [
            7890, 8080, 8000, 80, 10809, 10808, 443, 3128, 8888, 7897, 1080, 7891, 8388, 8443,
        ],
        Some(ProxyProtocol::Https) => [
            443, 8443, 7890, 8080, 8000, 80, 10808, 10809, 8888, 3128, 7897, 1080, 7891, 8388,
        ],
        Some(ProxyProtocol::Shadowsocks) => [
            8388, 443, 7890, 10808, 8080, 8000, 80, 1080, 7897, 8443, 8888, 10809, 7891, 3128,
        ],
        Some(ProxyProtocol::L2tp) => [
            1701, 443, 7890, 10808, 8080, 8000, 80, 1080, 7897, 8443, 8888, 10809, 7891, 3128,
        ],
        Some(ProxyProtocol::Pptp) => [
            1723, 443, 7890, 10808, 8080, 8000, 80, 1080, 7897, 8443, 8888, 10809, 7891, 3128,
        ],
        None | Some(ProxyProtocol::Socks5 | ProxyProtocol::Socks4a) => [
            7890, 10808, 1080, 8080, 8000, 443, 80, 7891, 7897, 10809, 8888, 3128, 8388, 8443,
        ],
    }
}

fn port_description(port: u16) -> &'static str {
    match port {
        7890 => common::suggest_port_clash(),
        10808 => common::suggest_port_xray_socks(),
        10809 => common::suggest_port_xray_http(),
        1080 => common::suggest_port_socks5(),
        8080 | 3128 => common::suggest_port_http_proxy(),
        8000 => common::suggest_port_local_proxy(),
        80 => common::suggest_port_http(),
        443 => common::suggest_port_https(),
        8443 => common::suggest_port_https_alt(),
        7891 => common::suggest_port_clash_socks(),
        7897 => common::suggest_port_clash_alt(),
        8888 => common::suggest_port_debug_proxy(),
        8388 => common::suggest_port_ss(),
        1701 => common::suggest_port_l2tp(),
        1723 => common::suggest_port_pptp(),
        _ => "",
    }
}

/// UTF-8-safe split into `(prefix, matched, suffix)` for inline highlighting.
pub(crate) fn split_highlight<'a>(text: &'a str, query: &str) -> (&'a str, &'a str, &'a str) {
    let q = query.trim();
    if q.is_empty() {
        return ("", "", text);
    }
    let pos = if text.is_ascii() && q.is_ascii() {
        text.to_ascii_lowercase().find(&q.to_ascii_lowercase())
    } else {
        text.find(q)
    };
    match pos {
        Some(start) if text.is_char_boundary(start) && text.is_char_boundary(start + q.len()) => (
            &text[..start],
            &text[start..start + q.len()],
            &text[start + q.len()..],
        ),
        _ => ("", "", text),
    }
}
