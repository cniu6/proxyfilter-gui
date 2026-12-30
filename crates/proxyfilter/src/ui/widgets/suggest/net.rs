//! Listen-address (`IP:port`), DNS (comma-separated Plain/DoH/Mixed), DNS
//! listen port, and FakeIP pool autocomplete builders.
use super::items::{finalize, Suggestion, SuggestionGroup};
use crate::i18n::common;
use proxyfilter_core::{parse_dns_upstream, NetworkInterfaceInfo};
use std::collections::HashSet;
use std::net::{IpAddr, SocketAddr};

const MAX_TOTAL: usize = 12;

type DescFn = fn() -> &'static str;

const LISTEN_PORTS: &[(u16, DescFn)] = &[
    (8765, common::suggest_port_default),
    (7890, common::suggest_port_clash),
    (10808, common::suggest_port_xray_socks),
    (1080, common::suggest_port_socks5),
    (8080, common::suggest_port_http_proxy),
    (8000, common::suggest_port_local_proxy),
    (10809, common::suggest_port_xray_http),
    (9000, common::suggest_port_forward),
    (8888, common::suggest_port_debug_proxy),
    (3128, common::suggest_port_http_proxy),
];

const LOOPBACK_LISTENS: &[&str] = &[
    "127.0.0.1:8765",
    "127.0.0.1:7890",
    "127.0.0.1:10808",
    "127.0.0.1:1080",
    "127.0.0.1:8080",
    "127.0.0.1:8000",
    "127.0.0.1:10809",
    "127.0.0.1:9000",
    "[::1]:8765",
    "[::1]:7890",
];

const PLAIN_DNS: &[(&str, DescFn)] = &[
    ("1.1.1.1", common::suggest_dns_cloudflare),
    ("8.8.8.8", common::suggest_dns_google),
    ("223.5.5.5", common::suggest_dns_ali),
    ("119.29.29.29", common::suggest_dns_dnspod),
    ("9.9.9.9", common::suggest_dns_quad9),
    ("114.114.114.114", common::suggest_dns_114),
    ("1.0.0.1", common::suggest_dns_cloudflare),
    ("8.8.4.4", common::suggest_dns_google),
    ("223.6.6.6", common::suggest_dns_ali),
    ("[2606:4700:4700::1111]", common::suggest_dns_ipv6),
    ("[2001:4860:4860::8888]", common::suggest_dns_ipv6),
];

const DOH_IP: &[&str] = &[
    "https://1.1.1.1/dns-query",
    "https://8.8.8.8/dns-query",
    "https://223.5.5.5/dns-query",
    "https://9.9.9.9/dns-query",
    "https://1.12.12.12/dns-query",
];

const DOH_DOMAIN: &[&str] = &[
    "https://dns.alidns.com/dns-query",
    "https://doh.pub/dns-query",
    "https://dns.google/dns-query",
    "https://cloudflare-dns.com/dns-query",
];

const DNS_PORTS: &[(u16, DescFn)] = &[
    (5300, common::suggest_dns_port_default),
    (5353, common::suggest_dns_port_alt),
    (1053, common::suggest_dns_port_alt),
    (53, common::suggest_dns_port_std),
    (7874, common::suggest_dns_port_alt),
    (5354, common::suggest_dns_port_alt),
];

const FAKEIP_POOLS: &[(&str, DescFn)] = &[
    ("198.18.0.0/15", common::suggest_fakeip_pool_default),
    ("198.18.0.0/16", common::suggest_fakeip_pool_default),
    ("100.64.0.0/10", common::suggest_fakeip_pool_cgnat),
    ("10.255.0.0/16", common::suggest_fakeip_pool_private),
];

/// Usable non-loopback address from an active local network adapter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LocalNicAddr {
    pub nic_id: String,
    pub nic_name: String,
    pub ip: IpAddr,
}

impl LocalNicAddr {
    pub(crate) fn from_nics(nics: &[NetworkInterfaceInfo]) -> Vec<Self> {
        let mut out = Vec::new();
        for nic in nics {
            if !nic.is_up {
                continue;
            }
            for raw in nic.ipv4.iter().chain(&nic.ipv6) {
                let text = raw.split('/').next().unwrap_or("").trim();
                let Ok(ip) = text.parse::<IpAddr>() else {
                    continue;
                };
                let ip = ip.to_canonical();
                if ip.is_loopback() || forbidden_ip(ip) {
                    continue;
                }
                out.push(Self {
                    nic_id: nic.id.clone(),
                    nic_name: nic.name.clone(),
                    ip,
                });
            }
        }
        out
    }
}

fn forbidden_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            v4.is_unspecified() || v4.is_broadcast() || v4.is_multicast() || v4.is_link_local()
        }
        IpAddr::V6(v6) => {
            v6.is_unspecified() || v6.is_multicast() || (v6.segments()[0] & 0xffc0) == 0xfe80
        }
    }
}

fn canonical_socket(raw: &str) -> Option<SocketAddr> {
    let addr = raw.trim().parse::<SocketAddr>().ok()?;
    Some(SocketAddr::new(addr.ip().to_canonical(), addr.port()))
}

fn parse_ip_colon_prefix(raw: &str) -> Option<(IpAddr, &str)> {
    if let Some(rest) = raw.strip_prefix('[') {
        let (addr, port_prefix) = rest.split_once("]:")?;
        let ip = addr.parse::<IpAddr>().ok()?.to_canonical();
        return Some((ip, port_prefix));
    }
    let (addr, port_prefix) = raw.rsplit_once(':')?;
    if addr.contains(':') || !port_prefix.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let ip = addr.parse::<IpAddr>().ok()?.to_canonical();
    Some((ip, port_prefix))
}

fn listen_port_desc(port: u16) -> &'static str {
    LISTEN_PORTS
        .iter()
        .find(|(p, _)| *p == port)
        .map_or("", |(_, f)| f())
}

fn plain_item(
    value: String,
    display: Option<String>,
    highlight_query: Option<String>,
    detail: impl Into<gpui_kit::SharedString>,
    group: SuggestionGroup,
    paired_nic_id: Option<String>,
) -> Suggestion {
    Suggestion {
        value,
        display: display.map(Into::into),
        highlight_query,
        paired_port: None,
        paired_protocol: None,
        paired_nic_id,
        badge: None,
        detail: detail.into(),
        group,
    }
}

/// Autocomplete suggestions for `IP:port` / `[IPv6]:port` listen addresses.
pub(crate) fn listen_suggestions(
    query: &str,
    user_typed: bool,
    allow_lan: bool,
    suggested_next: Option<&str>,
    used_addrs: &[String],
    nics: &[LocalNicAddr],
) -> Vec<Suggestion> {
    let q = query.trim();
    let used: HashSet<SocketAddr> = used_addrs
        .iter()
        .filter_map(|s| canonical_socket(s))
        .collect();
    if let Some((ip, port_prefix)) = parse_ip_colon_prefix(q) {
        if ip.is_loopback() || (allow_lan && !forbidden_ip(ip)) {
            let nic = (!ip.is_loopback())
                .then(|| nics.iter().find(|n| n.ip == ip))
                .flatten();
            let mut ranked = Vec::new();
            for (idx, &(port, desc)) in LISTEN_PORTS.iter().enumerate() {
                let candidate = SocketAddr::new(ip, port);
                if used.contains(&candidate) {
                    continue;
                }
                let p_text = port.to_string();
                let score = if port_prefix.is_empty() || p_text.starts_with(port_prefix) {
                    Some(0u8)
                } else if p_text.contains(port_prefix) {
                    Some(1)
                } else {
                    None
                };
                if let Some(score) = score {
                    ranked.push((score, idx, candidate, desc));
                }
            }
            ranked.sort_by_key(|&(score, idx, _, _)| (score, idx));
            let results: Vec<Suggestion> = ranked
                .into_iter()
                .take(MAX_TOTAL)
                .map(|(_, _, addr, desc)| {
                    plain_item(
                        addr.to_string(),
                        None,
                        None,
                        nic.map(|n| common::suggest_local_nic(&n.nic_name))
                            .unwrap_or_else(|| desc().to_owned()),
                        SuggestionGroup::Common,
                        nic.map(|n| n.nic_id.clone()),
                    )
                })
                .collect();
            return finalize(results, q, user_typed, || {
                listen_suggestions("", false, allow_lan, suggested_next, used_addrs, nics)
            });
        }
    }
    let q_lower = q.to_ascii_lowercase();
    let mut results = Vec::new();
    let mut seen = HashSet::new();
    if let Some(next) = suggested_next.map(str::trim).filter(|s| !s.is_empty()) {
        if let Some(addr) = canonical_socket(next) {
            let lower = next.to_ascii_lowercase();
            if q.is_empty() || lower.contains(&q_lower) {
                seen.insert(addr);
                results.push(plain_item(
                    next.to_owned(),
                    None,
                    None,
                    common::suggest_next_free(),
                    SuggestionGroup::QuickFill,
                    None,
                ));
            }
        }
    }
    let mut ranked = Vec::new();
    for (idx, &raw) in LOOPBACK_LISTENS.iter().enumerate() {
        let Some(addr) = canonical_socket(raw) else {
            continue;
        };
        if used.contains(&addr) || seen.contains(&addr) {
            continue;
        }
        let lower = raw.to_ascii_lowercase();
        let score = if q.is_empty() || lower.starts_with(&q_lower) {
            Some(0u8)
        } else if lower.contains(&q_lower) {
            Some(1)
        } else {
            None
        };
        if let Some(score) = score {
            ranked.push((
                score,
                idx,
                raw.to_owned(),
                listen_port_desc(addr.port()).to_owned(),
                None,
            ));
        }
    }
    if allow_lan {
        for (i, nic) in nics.iter().take(4).enumerate() {
            let Some(port) = [8765u16, 7890, 10808, 8080, 9000]
                .into_iter()
                .find(|&p| !used.contains(&SocketAddr::new(nic.ip, p)))
            else {
                continue;
            };
            let addr = SocketAddr::new(nic.ip, port);
            if seen.contains(&addr) {
                continue;
            }
            let text = addr.to_string();
            let lower = text.to_ascii_lowercase();
            let name_lower = nic.nic_name.to_lowercase();
            let score = if q.is_empty() || lower.starts_with(&q_lower) {
                Some(0u8)
            } else if lower.contains(&q_lower) {
                Some(1)
            } else if name_lower.contains(&q.to_lowercase()) {
                Some(2)
            } else {
                None
            };
            if let Some(score) = score {
                ranked.push((
                    score,
                    LOOPBACK_LISTENS.len() + i,
                    text,
                    common::suggest_local_nic(&nic.nic_name),
                    Some(nic.nic_id.clone()),
                ));
            }
        }
    }
    ranked.sort_by_key(|&(score, idx, ..)| (score, idx));
    for (_, _, text, detail, nic_id) in ranked {
        results.push(plain_item(
            text,
            None,
            None,
            detail,
            SuggestionGroup::Common,
            nic_id,
        ));
    }
    results.truncate(MAX_TOTAL);
    finalize(results, q, user_typed, || {
        listen_suggestions("", false, allow_lan, suggested_next, used_addrs, nics)
    })
}

/// Which DNS formats an input accepts and how to rank them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DnsKind {
    PlainOnly,
    DohOnly { prefer_ip: bool },
    Mixed { prefer_doh: bool },
}

fn collect_dns_tokens(s: &str) -> Vec<&str> {
    s.split([',', ';'])
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .collect()
}

fn split_dns_query(
    query: &str,
    user_typed: bool,
    max_items: Option<usize>,
) -> Option<(String, HashSet<String>, String)> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return Some((String::new(), HashSet::new(), String::new()));
    }
    if trimmed.ends_with([',', ';']) {
        let tokens = collect_dns_tokens(trimmed);
        if max_items.is_some_and(|limit| tokens.len() >= limit) {
            return None;
        }
        let committed = tokens.iter().map(|t| t.to_ascii_lowercase()).collect();
        let prefix = if tokens.is_empty() {
            String::new()
        } else {
            format!("{}, ", tokens.join(", "))
        };
        return Some((prefix, committed, String::new()));
    }
    if !user_typed {
        let tokens = collect_dns_tokens(trimmed);
        if !tokens.is_empty() && tokens.iter().all(|t| parse_dns_upstream(t).is_some()) {
            if max_items.is_some_and(|limit| tokens.len() >= limit) {
                return None;
            }
            let committed = tokens.iter().map(|t| t.to_ascii_lowercase()).collect();
            let prefix = format!("{}, ", tokens.join(", "));
            return Some((prefix, committed, String::new()));
        }
    }
    if let Some(pos) = trimmed.rfind([',', ';']) {
        let tokens = collect_dns_tokens(&trimmed[..pos]);
        if max_items.is_some_and(|limit| tokens.len() >= limit) {
            return None;
        }
        let committed = tokens.iter().map(|t| t.to_ascii_lowercase()).collect();
        let prefix = if tokens.is_empty() {
            String::new()
        } else {
            format!("{}, ", tokens.join(", "))
        };
        let active = trimmed[pos + 1..].trim().to_owned();
        return Some((prefix, committed, active));
    }
    Some((String::new(), HashSet::new(), trimmed.to_owned()))
}

fn push_dns_candidate(
    out: &mut Vec<(u8, usize, String, String, SuggestionGroup)>,
    seen: &mut HashSet<String>,
    prefix_idx: usize,
    server: &str,
    detail: &str,
    group: SuggestionGroup,
    active_lower: &str,
) {
    let lower = server.to_ascii_lowercase();
    if !seen.insert(lower.clone()) {
        return;
    }
    let score = if active_lower.is_empty() || lower.starts_with(active_lower) {
        Some(0u8)
    } else if lower.contains(active_lower) {
        Some(1)
    } else {
        None
    };
    if let Some(score) = score {
        out.push((
            score,
            prefix_idx,
            server.to_owned(),
            detail.to_owned(),
            group,
        ));
    }
}

type DnsEntry = (u8, usize, String, String, SuggestionGroup);

fn push_plain_dns(
    list: &mut Vec<DnsEntry>,
    seen: &mut HashSet<String>,
    idx: &mut usize,
    active_lower: &str,
) {
    for &(server, desc) in PLAIN_DNS {
        push_dns_candidate(
            list,
            seen,
            *idx,
            server,
            desc(),
            SuggestionGroup::Common,
            active_lower,
        );
        *idx += 1;
    }
}

fn push_doh_dns(
    list: &mut Vec<DnsEntry>,
    seen: &mut HashSet<String>,
    idx: &mut usize,
    prefer_ip: bool,
    active_lower: &str,
) {
    let first = if prefer_ip { DOH_IP } else { DOH_DOMAIN };
    let second = if prefer_ip { DOH_DOMAIN } else { DOH_IP };
    let first_desc = if prefer_ip {
        common::suggest_doh_ip()
    } else {
        common::suggest_doh_domain()
    };
    let second_desc = if prefer_ip {
        common::suggest_doh_domain()
    } else {
        common::suggest_doh_ip()
    };
    for &server in first {
        push_dns_candidate(
            list,
            seen,
            *idx,
            server,
            first_desc,
            SuggestionGroup::Common,
            active_lower,
        );
        *idx += 1;
    }
    for &server in second {
        push_dns_candidate(
            list,
            seen,
            *idx,
            server,
            second_desc,
            SuggestionGroup::Common,
            active_lower,
        );
        *idx += 1;
    }
}

/// Token-aware autocomplete for comma-separated DNS / DoH lists.
pub(crate) fn dns_suggestions(
    query: &str,
    user_typed: bool,
    kind: DnsKind,
    existing_global: &[String],
    max_items: Option<usize>,
) -> Vec<Suggestion> {
    let Some((prefix, committed, active)) = split_dns_query(query, user_typed, max_items) else {
        return Vec::new();
    };
    let active_lower = active.to_ascii_lowercase();
    let mut seen = committed.clone();
    let mut existing = Vec::new();
    let mut common = Vec::new();
    if matches!(kind, DnsKind::Mixed { .. }) {
        for (idx, server) in existing_global.iter().enumerate() {
            push_dns_candidate(
                &mut existing,
                &mut seen,
                idx,
                server,
                common::suggest_global_dns(),
                SuggestionGroup::ExistingNode,
                &active_lower,
            );
        }
    }
    let mut idx = 0usize;
    match kind {
        DnsKind::PlainOnly => push_plain_dns(&mut common, &mut seen, &mut idx, &active_lower),
        DnsKind::DohOnly { prefer_ip } => {
            push_doh_dns(&mut common, &mut seen, &mut idx, prefer_ip, &active_lower);
        }
        DnsKind::Mixed { prefer_doh: true } => {
            push_doh_dns(&mut common, &mut seen, &mut idx, true, &active_lower);
            push_plain_dns(&mut common, &mut seen, &mut idx, &active_lower);
        }
        DnsKind::Mixed { prefer_doh: false } => {
            push_plain_dns(&mut common, &mut seen, &mut idx, &active_lower);
            push_doh_dns(&mut common, &mut seen, &mut idx, true, &active_lower);
        }
    }
    existing.sort_by_key(|&(score, pos, ..)| (score, pos));
    common.sort_by_key(|&(score, pos, ..)| (score, pos));
    let mut results = Vec::new();
    for (_, _, server, detail, group) in existing.into_iter().chain(common).take(MAX_TOTAL) {
        let value = format!("{prefix}{server}");
        let display = (!prefix.is_empty()).then_some(server);
        results.push(plain_item(
            value,
            display,
            Some(active.clone()),
            detail,
            group,
            None,
        ));
    }
    let fallback_prefix = prefix.clone();
    finalize(results, &active, user_typed, || {
        dns_suggestions(&fallback_prefix, false, kind, existing_global, max_items)
    })
}

/// Autocomplete suggestions for the built-in DNS listener port.
pub(crate) fn dns_port_suggestions(query: &str, user_typed: bool) -> Vec<Suggestion> {
    let q = query.trim();
    let mut ranked = Vec::new();
    for (idx, &(port, desc)) in DNS_PORTS.iter().enumerate() {
        let text = port.to_string();
        let score = if q.is_empty() || text.starts_with(q) {
            Some(0u8)
        } else if text.contains(q) {
            Some(1)
        } else {
            None
        };
        if let Some(score) = score {
            ranked.push((score, idx, text, desc));
        }
    }
    ranked.sort_by_key(|&(score, idx, _, _)| (score, idx));
    let results = ranked
        .into_iter()
        .map(|(_, _, text, desc)| {
            plain_item(text, None, None, desc(), SuggestionGroup::Common, None)
        })
        .collect();
    finalize(results, q, user_typed, || dns_port_suggestions("", false))
}

/// Autocomplete suggestions for the FakeIP IPv4 CIDR pool.
pub(crate) fn fakeip_pool_suggestions(query: &str, user_typed: bool) -> Vec<Suggestion> {
    let q = query.trim();
    let q_lower = q.to_ascii_lowercase();
    let mut ranked = Vec::new();
    for (idx, &(pool, desc)) in FAKEIP_POOLS.iter().enumerate() {
        let lower = pool.to_ascii_lowercase();
        let score = if q.is_empty() || lower.starts_with(&q_lower) {
            Some(0u8)
        } else if lower.contains(&q_lower) {
            Some(1)
        } else {
            None
        };
        if let Some(score) = score {
            ranked.push((score, idx, pool, desc));
        }
    }
    ranked.sort_by_key(|&(score, idx, _, _)| (score, idx));
    let results = ranked
        .into_iter()
        .map(|(_, _, pool, desc)| {
            plain_item(
                pool.to_owned(),
                None,
                None,
                desc(),
                SuggestionGroup::Common,
                None,
            )
        })
        .collect();
    finalize(results, q, user_typed, || {
        fakeip_pool_suggestions("", false)
    })
}
