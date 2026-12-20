//! Proxifier XML route subset. Do not infer a protocol or proxy from label text.
mod render;
mod xml;
use super::{node, rule, AppConfig, ProxyProtocol, RoutingRule, RuleAction};
use crate::issue::{Issue, Position};
use anyhow::{anyhow, bail, ensure, Context, Result};
pub(super) use render::render;
use roxmltree::{Document, Node, ParsingOptions};
use std::collections::{HashMap, HashSet};
use std::net::IpAddr;
use xml::{container, field, optional, required, scalar};

fn proxy_id(text: &str) -> Result<u32> {
    ensure!(text.bytes().all(|c| c.is_ascii_digit()), Issue::PpxNumber);
    let id = text.parse::<u32>().context(Issue::PpxNumber)?;
    ensure!(id > 0, Issue::PpxNumber);
    Ok(id)
}

/// A credential keeps its exact characters; only the XML itself is decoded.
fn credential(auth: Node<'_, '_>, tag: &str) -> Result<Option<String>> {
    let Some(elem) = optional(auth, tag)? else {
        return Ok(None);
    };
    ensure!(elem.attributes().len() == 0, Issue::PpxUnknown);
    ensure!(
        elem.children().all(|n| n.is_text()) && elem.children().count() <= 1,
        Issue::PpxValue
    );
    let value = elem.text().unwrap_or_default();
    ensure!(!value.is_empty(), Issue::PpxEmpty);
    Ok(Some(value.to_owned()))
}

/// Proxifier's per-proxy `<Authentication enabled=..>`. A disabled block
/// carries no credentials.
fn authentication(p: Node<'_, '_>) -> Result<(Option<String>, Option<String>)> {
    let Some(auth) = optional(p, "Authentication")? else {
        return Ok((None, None));
    };
    container(auth, &["enabled"], &["Username", "Password"])?;
    match auth.attribute("enabled") {
        Some("true") => Ok((credential(auth, "Username")?, credential(auth, "Password")?)),
        Some("false") => Ok((None, None)),
        _ => bail!(Issue::PpxEnabled),
    }
}

fn proxies(list: Node<'_, '_>, cfg: &mut AppConfig) -> Result<HashMap<u32, String>> {
    container(list, &[], &["Proxy"])?;
    let mut ids = HashMap::new();
    for p in list.children().filter(Node::is_element) {
        container(
            p,
            &["id", "type"],
            &["Address", "Port", "Label", "Options", "Authentication"],
        )?;
        let number = proxy_id(p.attribute("id").context(Issue::PpxNumber)?)?;
        let id = format!("ppx-proxy-{number}");
        ensure!(
            ids.insert(number, id.clone()).is_none(),
            Issue::PpxDuplicate
        );
        let protocol = match p.attribute("type") {
            Some("SOCKS5") => ProxyProtocol::Socks5,
            // SOCKS4 has no password; a name is sent to the proxy (SOCKS4a).
            Some("SOCKS4") => ProxyProtocol::Socks4a,
            // Proxifier's HTTPS type denotes an HTTP CONNECT proxy. It does
            // not request a TLS transport to the proxy server itself.
            Some("HTTPS") => ProxyProtocol::Http,
            _ => bail!(Issue::PpxProxy),
        };
        if let Some(options) = field(p, "Options")? {
            ensure!(options == "0", Issue::PpxOptions);
        }
        let host = field(p, "Address")?.context(Issue::PpxHost)?;
        let port = field(p, "Port")?
            .context(Issue::PpxPort)?
            .parse::<u16>()
            .context(Issue::PpxPort)?;
        // Unlabelled PPX servers must keep the same identity after renumbering.
        let label = field(p, "Label")?.unwrap_or_else(|| format!("PPX {host}:{port}"));
        let (username, password) = authentication(p)?;
        let mut imported = node(id, label, host, port, protocol, false);
        imported.username = username;
        imported.password = password;
        cfg.proxies.push(imported);
    }
    Ok(ids)
}

fn action(elem: Node<'_, '_>, ids: &HashMap<u32, String>) -> Result<RuleAction> {
    ensure!(elem.attributes().len() == 1, Issue::PpxType);
    let text = scalar(elem)?;
    match elem.attribute("type") {
        Some("Direct") if text.is_empty() => Ok(RuleAction::Direct),
        Some("Block") if text.is_empty() => Ok(RuleAction::Block),
        Some("Proxy") => Ok(RuleAction::Proxy(
            ids.get(&proxy_id(text)?)
                .context(Issue::PpxReference)?
                .clone(),
        )),
        _ => bail!(Issue::PpxChain),
    }
}

fn selectors(elem: Node<'_, '_>, tag: &str) -> Result<Vec<String>> {
    let Some(text) = field(elem, tag)? else {
        return Ok(Vec::new());
    };
    text.split(';')
        .map(|item| {
            let value = item.trim();
            ensure!(
                !value.is_empty()
                    && !value.contains([',', '!', '"'])
                    && !value.chars().any(char::is_control),
                Issue::PpxTerms
            );
            Ok(value.to_string())
        })
        .collect()
}

// PPX supports ranges like 192.0.2.1-192.0.2.15. The same text also passes
// DNS label validation. Never interpret an unsupported address as a domain.
fn check_domain(target: &str) -> Result<()> {
    let numeric = target.split(['.', '-']).all(|part| {
        part.bytes().all(|b| b.is_ascii_digit())
            || part
                .strip_prefix("0x")
                .or_else(|| part.strip_prefix("0X"))
                .is_some_and(|digits| digits.bytes().all(|b| b.is_ascii_hexdigit()))
    });
    ensure!(!numeric, Issue::PpxAddress);
    Ok(())
}

fn targets(rule: &mut RoutingRule, items: Vec<String>) -> Result<()> {
    let all: HashSet<_> = items.iter().map(String::as_str).collect();
    for t in &items {
        if let Ok(ip) = t.parse::<IpAddr>() {
            rule.cidrs
                .push(format!("{ip}/{}", if ip.is_ipv4() { 32 } else { 128 }));
        } else if t.contains('/') {
            rule.cidrs.push(t.clone());
        } else if let Some(suffix) = t.strip_prefix("*.") {
            // Native suffix selectors include the apex. A lone '*.x' must not acquire it.
            ensure!(all.contains(suffix), Issue::PpxApex);
            check_domain(suffix)?;
            rule.domains.push(format!(".{suffix}"));
        } else {
            ensure!(
                !t.starts_with('.') && !t.contains(['*', '?']),
                Issue::PpxWildcard
            );
            check_domain(t)?;
            if !all.contains(format!("*.{t}").as_str()) {
                rule.domains.push(t.clone());
            }
        }
    }
    ensure!(
        rule.cidrs.is_empty() || rule.domains.is_empty(),
        Issue::PpxAlternatives
    );
    Ok(())
}

fn parse_rule(elem: Node<'_, '_>, idx: usize, ids: &HashMap<u32, String>) -> Result<RoutingRule> {
    container(
        elem,
        &["enabled"],
        &["Name", "Applications", "Targets", "Ports", "Action"],
    )?;
    let mut r = rule("ppx", idx, action(required(elem, "Action")?, ids)?);
    r.enabled = match elem.attribute("enabled") {
        Some("true") => true,
        Some("false") => false,
        _ => bail!(Issue::PpxEnabled),
    };
    if let Some(name) = field(elem, "Name")? {
        r.name = name;
    }
    r.processes = selectors(elem, "Applications")?;
    r.ports = selectors(elem, "Ports")?;
    targets(&mut r, selectors(elem, "Targets")?)?;
    Ok(r)
}

pub(super) fn parse(raw: &str, cfg: &mut AppConfig) -> Result<RuleAction> {
    let options = ParsingOptions {
        allow_dtd: false,
        nodes_limit: 200_000,
        ..ParsingOptions::default()
    };
    let doc = Document::parse_with_options(raw, options).map_err(|_| anyhow!(Issue::PpxXml))?;
    let root = doc.root_element();
    ensure!(root.has_tag_name("ProxifierProfile"), Issue::PpxRoot);
    container(
        root,
        &["version", "platform", "product_id", "product_minver"],
        &["ProxyList", "RuleList", "ChainList"],
    )?;
    ensure!(
        matches!(root.attribute("version"), None | Some("102")),
        Issue::PpxVersion
    );
    if let Some(chains) = optional(root, "ChainList")? {
        container(chains, &[], &[])?;
    }
    let ids = optional(root, "ProxyList")?
        .map(|list| proxies(list, cfg))
        .transpose()?
        .unwrap_or_default();
    let list = required(root, "RuleList")?;
    container(list, &[], &["Rule"])?;
    let mut default = None;
    for (i, elem) in list.children().filter(Node::is_element).enumerate() {
        ensure!(default.is_none(), Issue::PpxOrder);
        let r = parse_rule(elem, i, &ids).context(Position::Rule(i + 1))?;
        if r.enabled
            && r.processes.is_empty()
            && r.ports.is_empty()
            && r.cidrs.is_empty()
            && r.domains.is_empty()
        {
            default = Some(r.action);
        } else {
            cfg.rules.push(r);
        }
    }
    default.context(Issue::PpxDefault)
}
