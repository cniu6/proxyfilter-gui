//! A routing subset with no DNS, TUN, listener policy, remote providers or groups.
mod selectors;
use super::{node, rule, AppConfig, ProxyProtocol, RoutingRule, RuleAction};
use crate::issue::{Issue, Position};
use crate::model::ShadowsocksCipher;
use anyhow::{anyhow, bail, ensure, Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

// These wire records are deliberately strict. Missing selectors, servers, or
// actions cannot be repaired with profile defaults without changing policy.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
struct Routing {
    mode: Option<String>,
    #[serde(default)]
    allow_lan: bool,
    #[serde(default)]
    proxies: Vec<Proxy>,
    rules: Vec<String>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Proxy {
    name: String,
    #[serde(rename = "type")]
    protocol: String,
    server: String,
    port: u16,
    #[serde(default)]
    udp: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    username: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    password: Option<String>,
    /// Shadowsocks AEAD cipher name (`ss` only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    cipher: Option<String>,
    /// TLS to the proxy (`http` only).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    tls: bool,
    #[serde(
        default,
        rename = "skip-cert-verify",
        skip_serializing_if = "std::ops::Not::not"
    )]
    skip_cert_verify: bool,
}

/// Reject YAML anchors (`&`), aliases (`*`) and tags (`!`) so untrusted input
/// cannot expand. Quoted scalars may contain them (passwords often do), so
/// those are skipped: a quote only opens a scalar where a YAML node can
/// start, never inside a plain word such as `it's`.
fn has_yaml_indicator(raw: &str) -> bool {
    let mut quote: Option<char> = None;
    let mut node_start = true;
    let mut adjacent_colon_ok = false;
    let mut comment = false;
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        if comment {
            comment = !matches!(c, '\n' | '\r' | '\u{85}' | '\u{2028}' | '\u{2029}');
            node_start = !comment;
            adjacent_colon_ok = false;
            continue;
        }
        if let Some(q) = quote {
            if q == '"' && c == '\\' {
                chars.next();
            } else if c == q {
                if q == '\'' && chars.peek() == Some(&'\'') {
                    chars.next();
                } else {
                    quote = None;
                    node_start = false;
                    adjacent_colon_ok = true;
                }
            }
            continue;
        }
        match c {
            '&' | '*' | '!' if node_start => return true,
            // Reject block scalars (`|` / `>`): an unmatched quote inside one
            // would otherwise hide subsequent anchors, aliases, or tags.
            '|' | '>' if node_start => return true,
            '#' if node_start => {
                comment = true;
                adjacent_colon_ok = false;
            }
            '\'' | '"' if node_start => {
                quote = Some(c);
                adjacent_colon_ok = false;
            }
            c if c.is_whitespace() || matches!(c, '\u{feff}' | ',' | '[' | '{') => {
                node_start = true;
                adjacent_colon_ok = false;
            }
            ']' | '}' => {
                node_start = false;
                adjacent_colon_ok = true;
            }
            ':' => {
                node_start = adjacent_colon_ok
                    || chars.peek().is_none_or(|n| {
                        n.is_whitespace() || matches!(n, ',' | '[' | ']' | '{' | '}')
                    });
                adjacent_colon_ok = false;
            }
            '-' | '?' => {
                node_start = chars.peek().is_none_or(|n| n.is_whitespace());
                adjacent_colon_ok = false;
            }
            _ => {
                node_start = false;
                adjacent_colon_ok = false;
            }
        }
    }
    false
}

fn check_name(name: &str, seen: &mut HashSet<String>) -> Result<()> {
    let upper = name.to_uppercase();
    ensure!(
        !name.is_empty()
            && name.trim() == name
            && !name.contains([',', '&', '*', '!'])
            && !name.chars().any(char::is_control),
        Issue::ClashName
    );
    ensure!(
        !matches!(
            upper.as_str(),
            "DIRECT" | "REJECT" | "REJECT-DROP" | "PASS" | "GLOBAL" | "COMPATIBLE" | "MATCH"
        ) && seen.insert(upper),
        Issue::ClashReserved
    );
    Ok(())
}

fn resolve(target: &str, ids: &HashMap<String, String>) -> Result<RuleAction> {
    match target {
        "DIRECT" => Ok(RuleAction::Direct),
        "REJECT" => Ok(RuleAction::Block),
        _ => Ok(RuleAction::Proxy(
            ids.get(target).context(Issue::ClashReference)?.clone(),
        )),
    }
}

pub(super) fn parse(raw: &str, cfg: &mut AppConfig) -> Result<RuleAction> {
    // A routing document needs neither YAML aliases nor tags. Forbid their
    // indicators before deserialization to bound expansion of untrusted input.
    ensure!(!has_yaml_indicator(raw), Issue::ClashSyntax);
    let profile: Routing = serde_yaml_ng::from_str(raw).map_err(|_| anyhow!(Issue::ClashFormat))?;
    ensure!(
        !profile.allow_lan
            && profile
                .mode
                .as_deref()
                .is_none_or(|m| m.eq_ignore_ascii_case("rule")),
        Issue::ClashMode
    );
    let mut ids = HashMap::new();
    let mut seen = HashSet::new();
    for p in profile.proxies {
        check_name(&p.name, &mut seen)?;
        let protocol = match (p.protocol.as_str(), p.tls) {
            ("http", false) => ProxyProtocol::Http,
            ("http", true) => ProxyProtocol::Https,
            ("socks5", false) => ProxyProtocol::Socks5,
            ("socks4", false) => ProxyProtocol::Socks4a,
            ("ss", false) => ProxyProtocol::Shadowsocks,
            _ => bail!(Issue::ClashProtocol),
        };
        ensure!(
            !p.skip_cert_verify || protocol == ProxyProtocol::Https,
            Issue::ClashProtocol
        );
        let cipher = match p.cipher.as_deref() {
            Some(name) => Some(ShadowsocksCipher::from_name(name).context(Issue::ClashProtocol)?),
            None => None,
        };
        let id = format!("clash-proxy-{}", ids.len() + 1);
        ids.insert(p.name.clone(), id.clone());
        let mut imported = node(id, p.name, p.server, p.port, protocol, p.udp);
        imported.username = p.username;
        imported.password = p.password;
        imported.cipher = cipher;
        imported.tls_skip_verify = p.skip_cert_verify;
        cfg.proxies.push(imported);
    }
    let mut default = None;
    for (index, text) in profile.rules.iter().enumerate() {
        ensure!(default.is_none(), Issue::ClashOrder);
        ensure!(!text.chars().any(char::is_control), Issue::ClashControl);
        let fields: Vec<&str> = text.splitn(5, ',').map(str::trim).collect();
        if let ["MATCH", target] = fields.as_slice() {
            default = Some(resolve(target, &ids)?);
            continue;
        }
        let [kind, value, target, options @ ..] = fields.as_slice() else {
            bail!(Issue::ClashCondition.at(Position::Rule(index + 1)))
        };
        let mut r = rule("clash", index, resolve(target, &ids)?);
        selectors::read(&mut r, kind, value, options).context(Position::Rule(index + 1))?;
        cfg.rules.push(r);
    }
    default.context(Issue::ClashDefault)
}

fn target<'a>(action: &RuleAction, names: &HashMap<&str, &'a str>) -> Result<&'a str> {
    match action {
        RuleAction::Direct => Ok("DIRECT"),
        RuleAction::Block => Ok("REJECT"),
        RuleAction::Proxy(id) => names.get(id.as_str()).copied().context(Issue::ClashTarget),
        _ => bail!(Issue::ClashRoute),
    }
}

pub(super) fn render(cfg: &AppConfig, rules: Vec<&RoutingRule>) -> Result<String> {
    let mut output = Routing {
        mode: Some("rule".into()),
        allow_lan: false,
        proxies: vec![],
        rules: vec![],
    };
    let mut names = HashMap::new();
    let mut seen = HashSet::new();
    for p in &cfg.proxies {
        check_name(&p.name, &mut seen)?;
        names.insert(p.id.as_str(), p.name.as_str());
        let protocol = match p.protocol {
            ProxyProtocol::Socks5 => "socks5",
            ProxyProtocol::Socks4a => "socks4",
            ProxyProtocol::Http | ProxyProtocol::Https => "http",
            ProxyProtocol::Shadowsocks => "ss",
            // Clash has no type for a VPN server.
            ProxyProtocol::L2tp | ProxyProtocol::Pptp => bail!(Issue::ClashExport),
        };
        output.proxies.push(Proxy {
            name: p.name.clone(),
            protocol: protocol.into(),
            server: p.host.clone(),
            port: p.port,
            udp: p.supports_udp,
            username: p.username.clone(),
            password: p.password.clone(),
            cipher: p.cipher.map(|c| c.name().to_owned()),
            tls: p.protocol == ProxyProtocol::Https,
            skip_cert_verify: p.tls_skip_verify,
        });
    }
    // A short proxy ID may refer to a much larger display name. Bound the
    // repeated target text BEFORE expanding an OR selector into many lines.
    let mut budget = super::MAX_PROFILE_BYTES;
    for (index, r) in rules.iter().enumerate() {
        let name = target(&r.action, &names)?;
        let count = r.processes.len() + r.domains.len() + r.cidrs.len() + r.ports.len();
        let repeated = count.max(1).saturating_mul(name.len().saturating_add(1));
        budget = budget
            .checked_sub(repeated)
            .context(Issue::ClashExpansion)?;
        selectors::write(&mut output.rules, r, name).context(Position::Rule(index + 1))?;
    }
    output
        .rules
        .push(format!("MATCH,{}", target(&cfg.default_action, &names)?));
    serde_yaml_ng::to_string(&output).map_err(|_| anyhow!(Issue::ClashYaml))
}
