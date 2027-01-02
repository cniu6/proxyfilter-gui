//! Proxifier XML routing import and export.
//!
//! Import converts entry by entry: a rule or entry this program cannot express
//! is skipped and listed in [`ImportNote`]s, never silently widened, and never
//! makes the whole file fail. Do not infer a protocol or proxy from label text.
mod render;
mod xml;
use super::{node, rule, AppConfig, ImportNote, ProxyProtocol, RoutingRule, RuleAction};
use crate::issue::Issue;
use crate::model::NicMissingPolicy;
use crate::rules::terms;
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

fn issue_of(err: &anyhow::Error) -> Issue {
    err.chain()
        .find_map(|e| e.downcast_ref::<Issue>().copied())
        .unwrap_or(Issue::PpxFields)
}

/// One `<Proxy>`; `None` id is reported by the caller.
fn proxy(p: Node<'_, '_>, number: u32) -> Result<(crate::model::ProxyNode, bool)> {
    container(
        p,
        &["id", "type"],
        &["Address", "Port", "Label", "Options", "Authentication"],
    )?;
    let protocol = match p.attribute("type") {
        Some("SOCKS5") => ProxyProtocol::Socks5,
        // SOCKS4 has no password; a name is sent to the proxy (SOCKS4a).
        Some("SOCKS4") => ProxyProtocol::Socks4a,
        // Proxifier's HTTPS type denotes an HTTP CONNECT proxy. It does
        // not request a TLS transport to the proxy server itself.
        Some("HTTPS") => ProxyProtocol::Http,
        _ => bail!(Issue::PpxProxy),
    };
    let options = field(p, "Options")?;
    if let Some(options) = &options {
        ensure!(
            options.bytes().all(|c| c.is_ascii_digit()),
            Issue::PpxOptions
        );
    }
    let host =
        crate::model::bare_ip_host(&field(p, "Address")?.context(Issue::PpxHost)?).to_owned();
    ensure!(crate::config::valid_proxy_host(&host), Issue::PpxHost);
    let port = field(p, "Port")?
        .context(Issue::PpxPort)?
        .parse::<u16>()
        .context(Issue::PpxPort)?;
    ensure!(port > 0, Issue::PpxPort);
    // Unlabelled PPX servers must keep the same identity after renumbering.
    let label = field(p, "Label")?.unwrap_or_else(|| format!("PPX {host}:{port}"));
    ensure!(
        !label.trim().is_empty() && !label.chars().any(char::is_control),
        Issue::PpxFields
    );
    let (username, password) = authentication(p)?;
    let mut imported = node(
        format!("ppx-proxy-{number}"),
        label,
        host,
        port,
        protocol,
        false,
    );
    imported.username = username;
    imported.password = password;
    if let Some(issue) = imported.auth_issue() {
        bail!(issue);
    }
    Ok((imported, options.is_some_and(|o| o != "0")))
}

fn same_server(a: &crate::model::ProxyNode, b: &crate::model::ProxyNode) -> bool {
    a.name == b.name
        && a.host.eq_ignore_ascii_case(&b.host)
        && a.port == b.port
        && a.protocol == b.protocol
        && a.username == b.username
        && a.password == b.password
}

fn proxies(
    list: Node<'_, '_>,
    cfg: &mut AppConfig,
    notes: &mut Vec<ImportNote>,
) -> Result<HashMap<u32, String>> {
    container(list, &[], &["Proxy"])?;
    let mut ids: HashMap<u32, String> = HashMap::new();
    let mut seen_ids: HashSet<u32> = HashSet::new();
    let mut numbers: HashMap<String, u32> = HashMap::new();
    for p in list.children().filter(Node::is_element) {
        let number = match proxy_id(p.attribute("id").unwrap_or_default()) {
            Ok(id) => id,
            Err(err) => {
                notes.push(ImportNote::ProxySkipped {
                    proxy: 0,
                    issue: issue_of(&err),
                });
                continue;
            }
        };
        ensure!(seen_ids.insert(number), Issue::PpxDuplicate);
        let (imported, options) = match proxy(p, number) {
            Ok(found) => found,
            Err(err) => {
                notes.push(ImportNote::ProxySkipped {
                    proxy: number,
                    issue: issue_of(&err),
                });
                continue;
            }
        };
        if options {
            notes.push(ImportNote::ProxyOptionsIgnored { proxy: number });
        }
        // Proxifier allows the same server twice; usage could not be told apart here.
        if let Some(existing) = cfg.proxies.iter().find(|n| same_server(n, &imported)) {
            notes.push(ImportNote::ProxyMerged {
                proxy: number,
                into: numbers[&existing.id],
            });
            ids.insert(number, existing.id.clone());
            continue;
        }
        numbers.insert(imported.id.clone(), number);
        ids.insert(number, imported.id.clone());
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

/// Split a `;` list. Proxifier quotes names with spaces and tolerates empty
/// items (a trailing `;`); both are normalised here.
fn entries(elem: Node<'_, '_>, tag: &str) -> Result<Option<Vec<String>>> {
    let Some(text) = field(elem, tag)? else {
        return Ok(None);
    };
    let mut parts = Vec::new();
    let mut start = 0usize;
    let mut in_quotes = false;
    for (idx, ch) in text.char_indices() {
        match ch {
            '"' => in_quotes = !in_quotes,
            ';' if !in_quotes => {
                parts.push(&text[start..idx]);
                start = idx + ch.len_utf8();
            }
            _ => {}
        }
    }
    parts.push(&text[start..]);
    let list: Vec<String> = parts
        .into_iter()
        .map(|item| {
            let item = item.trim();
            item.strip_prefix('"')
                .and_then(|i| i.strip_suffix('"'))
                .unwrap_or(item)
                .trim()
                .to_owned()
        })
        .filter(|item| !item.is_empty())
        .collect();
    // An exclusion narrows the rule; dropping it would widen it. Skip the rule.
    ensure!(list.iter().all(|i| !i.starts_with('!')), Issue::PpxTerms);
    Ok(Some(list))
}

fn plain(entry: &str) -> bool {
    !entry.contains([',', '!', '"', '%']) && !entry.chars().any(char::is_control)
}

fn numeric(target: &str) -> bool {
    target.split(['.', '-', '*']).all(|part| {
        part.bytes().all(|b| b.is_ascii_digit())
            || part
                .strip_prefix("0x")
                .or_else(|| part.strip_prefix("0X"))
                .is_some_and(|digits| digits.bytes().all(|b| b.is_ascii_hexdigit()))
    })
}

/// Context for notes about one rule.
struct At<'a> {
    rule: usize,
    name: &'a str,
}

impl At<'_> {
    fn skip(&self, entry: &str) -> ImportNote {
        ImportNote::EntrySkipped {
            rule: self.rule,
            name: self.name.to_owned(),
            entry: entry.to_owned(),
        }
    }
}

fn targets(rule: &mut RoutingRule, items: &[String], at: &At<'_>, notes: &mut Vec<ImportNote>) {
    let all: HashSet<String> = items.iter().map(|s| s.to_ascii_lowercase()).collect();
    let mut net_count = 0usize;
    for t in items {
        if !plain(t) {
            notes.push(at.skip(t));
        } else if let Ok(ip) = t.parse::<IpAddr>() {
            if net_count >= terms::MAX_RULE_NETS {
                notes.push(at.skip(t));
                continue;
            }
            net_count += 1;
            rule.cidrs
                .push(format!("{ip}/{}", if ip.is_ipv4() { 32 } else { 128 }));
        } else if let Some(count) = (t.contains('/') || t.contains(':') || numeric(t))
            .then(|| terms::address_net_count(t))
            .flatten()
        {
            // CIDR, `a-b` ranges (IPv4/IPv6) and `10.2.*.*` wildcards are native address entries.
            if net_count + count > terms::MAX_RULE_NETS {
                notes.push(at.skip(t));
                continue;
            }
            net_count += count;
            rule.cidrs.push(t.clone());
        } else if let Some(suffix) = t.strip_prefix("*.") {
            if numeric(suffix) || suffix.ends_with(".*") || !terms::valid_domain_term(t) {
                notes.push(at.skip(t));
                continue;
            }
            let entry = format!(".{suffix}");
            if rule.domains.iter().any(|d| d.eq_ignore_ascii_case(&entry)) {
                continue;
            }
            // Native suffixes include the apex; Proxifier's `*.x` does not.
            if !all.contains(&suffix.to_ascii_lowercase()) {
                notes.push(ImportNote::SuffixAddsApex {
                    rule: at.rule,
                    name: at.name.to_owned(),
                    domain: suffix.to_owned(),
                });
            }
            rule.domains.push(entry);
        } else if !numeric(t) && !t.ends_with(".*") && terms::valid_domain_term(t) {
            // An apex also listed as `*.x` is covered by that suffix.
            if !all.contains(&format!("*.{}", t.to_ascii_lowercase())) {
                rule.domains.push(t.clone());
            }
        } else {
            notes.push(at.skip(t));
        }
    }
    let mut seen = HashSet::new();
    rule.domains.retain(|d| seen.insert(d.to_ascii_lowercase()));
    seen.clear();
    rule.cidrs.retain(|c| seen.insert(c.to_ascii_lowercase()));
    // Proxifier matches any listed target.
    rule.match_any_host = !rule.domains.is_empty() && !rule.cidrs.is_empty();
}

/// Name text of a rule even when the rest of it cannot be read.
fn rule_name(elem: Node<'_, '_>) -> String {
    elem.children()
        .find(|c| c.has_tag_name("Name"))
        .and_then(|n| n.text())
        .map(|t| t.trim().to_owned())
        .unwrap_or_default()
}

/// Parse one rule. `Ok(None)` means it was skipped and a note says why.
fn parse_rule(
    elem: Node<'_, '_>,
    idx: usize,
    ids: &HashMap<u32, String>,
    notes: &mut Vec<ImportNote>,
) -> Result<Option<RoutingRule>> {
    container(
        elem,
        &["enabled", "interfaceId", "skipIfInterfaceDown"],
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
    let name = r.name.clone();
    let at = At {
        rule: idx + 1,
        name: &name,
    };
    let mut local = Vec::new();
    if let Some(apps) = entries(elem, "Applications")? {
        for app in apps {
            if plain(&app) && !app.ends_with(['/', '\\']) {
                r.processes.push(app);
            } else {
                local.push(at.skip(&app));
            }
        }
        if r.processes.is_empty() {
            notes.push(ImportNote::RuleWouldWiden {
                rule: at.rule,
                name,
            });
            return Ok(None);
        }
    }
    if let Some(ports) = entries(elem, "Ports")? {
        for port in ports {
            if terms::valid_port_term(&port) {
                r.ports.push(port);
            } else {
                local.push(at.skip(&port));
            }
        }
        if r.ports.is_empty() {
            notes.push(ImportNote::RuleWouldWiden {
                rule: at.rule,
                name,
            });
            return Ok(None);
        }
    }
    if let Some(items) = entries(elem, "Targets")? {
        targets(&mut r, &items, &at, &mut local);
        if r.domains.is_empty() && r.cidrs.is_empty() {
            notes.append(&mut local);
            notes.push(ImportNote::RuleWouldWiden {
                rule: at.rule,
                name,
            });
            return Ok(None);
        }
    }
    notes.append(&mut local);
    if let Some(adapter) = elem.attribute("interfaceId") {
        let adapter = adapter.trim();
        ensure!(
            !adapter.is_empty() && plain(adapter) && adapter.len() <= 128,
            Issue::PpxValue
        );
        match &r.action {
            RuleAction::Direct => r.action = RuleAction::DirectNic(adapter.to_owned()),
            RuleAction::Proxy(_) => r.via_nic = Some(adapter.to_owned()),
            _ => {}
        }
        if !matches!(r.action, RuleAction::Block) {
            if elem.attribute("skipIfInterfaceDown") == Some("true") {
                r.nic_missing_policy = NicMissingPolicy::FallbackDirect;
            } else {
                // The rule still applies while the adapter is down: fail closed.
                r.nic_missing_policy = NicMissingPolicy::Block;
            }
            let default_target = r.enabled && catch_all(&r);
            let adapter_kept = !default_target || matches!(r.action, RuleAction::DirectNic(_));
            if adapter_kept {
                notes.push(ImportNote::AdapterBound {
                    rule: at.rule,
                    name: name.clone(),
                    adapter: adapter.to_owned(),
                });
            } else {
                notes.push(ImportNote::EntrySkipped {
                    rule: at.rule,
                    name: name.clone(),
                    entry: format!("interfaceId={adapter}"),
                });
            }
            if r.nic_missing_policy == NicMissingPolicy::FallbackDirect {
                if !default_target {
                    notes.push(ImportNote::AdapterFallback {
                        rule: at.rule,
                        name,
                    });
                } else {
                    notes.push(ImportNote::EntrySkipped {
                        rule: at.rule,
                        name,
                        entry: "skipIfInterfaceDown=true".to_owned(),
                    });
                }
            }
        }
    }
    Ok(Some(r))
}

fn catch_all(r: &RoutingRule) -> bool {
    r.processes.is_empty() && r.ports.is_empty() && r.cidrs.is_empty() && r.domains.is_empty()
}

pub(super) fn parse(
    raw: &str,
    cfg: &mut AppConfig,
    notes: &mut Vec<ImportNote>,
) -> Result<RuleAction> {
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
        &["Options", "ProxyList", "RuleList", "ChainList"],
    )?;
    ensure!(
        matches!(root.attribute("version"), None | Some("102")),
        Issue::PpxVersion
    );
    if optional(root, "Options")?.is_some() {
        notes.push(ImportNote::GlobalOptionsSkipped);
    }
    if let Some(chains) = optional(root, "ChainList")? {
        container(chains, &[], &["Chain"])?;
    }
    let ids = optional(root, "ProxyList")?
        .map(|list| proxies(list, cfg, notes))
        .transpose()?
        .unwrap_or_default();
    let list = required(root, "RuleList")?;
    container(list, &[], &["Rule"])?;
    let mut default: Option<RuleAction> = None;
    for (i, elem) in list.children().filter(Node::is_element).enumerate() {
        let r = match parse_rule(elem, i, &ids, notes) {
            Ok(Some(r)) => r,
            Ok(None) => continue,
            Err(err) => {
                notes.push(ImportNote::RuleSkipped {
                    rule: i + 1,
                    name: rule_name(elem),
                    issue: issue_of(&err),
                });
                continue;
            }
        };
        if default.is_some() {
            // Proxifier is first-match: nothing after a catch-all ever matches.
            if r.enabled {
                notes.push(ImportNote::AfterCatchAll {
                    rule: i + 1,
                    name: r.name.clone(),
                });
            }
            if !catch_all(&r) {
                cfg.rules.push(RoutingRule {
                    enabled: false,
                    ..r
                });
            }
        } else if r.enabled && catch_all(&r) {
            if r.name != "Default" {
                notes.push(ImportNote::CatchAllAsDefault {
                    rule: i + 1,
                    name: r.name.clone(),
                });
            }
            default = Some(r.action);
        } else {
            // Disabled catch-alls are Proxifier's separators; they stay as off rules.
            cfg.rules.push(r);
        }
    }
    Ok(default.unwrap_or_else(|| {
        notes.push(ImportNote::DefaultMissing);
        RuleAction::Direct
    }))
}

// PPX supports ranges like 192.0.2.1-192.0.2.15. The same text also passes
// DNS label validation. Never export an address as a domain.
fn check_domain(target: &str) -> Result<()> {
    ensure!(!numeric(target), Issue::PpxAddress);
    Ok(())
}
