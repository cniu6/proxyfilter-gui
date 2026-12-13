//! A routing subset with no DNS, TUN, listener policy, remote providers or groups.
mod selectors;
use super::{node, rule, AppConfig, ProxyProtocol, RoutingRule, RuleAction};
use crate::issue::{Issue, Position};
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
    ensure!(!raw.contains(['&', '*', '!']), Issue::ClashSyntax);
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
        let protocol = match p.protocol.as_str() {
            "http" => ProxyProtocol::Http,
            "socks5" => ProxyProtocol::Socks5,
            _ => bail!(Issue::ClashProtocol),
        };
        let id = format!("clash-proxy-{}", ids.len() + 1);
        ids.insert(p.name.clone(), id.clone());
        cfg.proxies
            .push(node(id, p.name, p.server, p.port, protocol, p.udp));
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
            ProxyProtocol::Http => "http",
            _ => bail!(Issue::ClashExport),
        };
        output.proxies.push(Proxy {
            name: p.name.clone(),
            protocol: protocol.into(),
            server: p.host.clone(),
            port: p.port,
            udp: p.supports_udp,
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
