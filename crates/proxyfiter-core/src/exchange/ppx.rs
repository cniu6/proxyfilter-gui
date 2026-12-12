//! Proxifier XML route subset. Do not infer a protocol or proxy from label text.
mod render;
mod xml;
use super::{node, rule, AppConfig, ProxyProtocol, RoutingRule, RuleAction};
use anyhow::{anyhow, bail, ensure, Context, Result};
pub(super) use render::render;
use roxmltree::{Document, Node, ParsingOptions};
use std::collections::{HashMap, HashSet};
use std::net::IpAddr;
use xml::{container, field, optional, required, scalar};

fn proxy_id(text: &str) -> Result<u32> {
    ensure!(
        text.bytes().all(|c| c.is_ascii_digit()),
        "PPX 代理编号必须为数字"
    );
    let id = text.parse::<u32>().context("PPX 代理编号无效")?;
    ensure!(id > 0, "PPX 代理编号必须大于零");
    Ok(id)
}

fn proxies(list: Node<'_, '_>, cfg: &mut AppConfig) -> Result<HashMap<u32, String>> {
    container(list, &[], &["Proxy"])?;
    let mut ids = HashMap::new();
    for p in list.children().filter(Node::is_element) {
        container(p, &["id", "type"], &["Address", "Port", "Label", "Options"])?;
        let number = proxy_id(p.attribute("id").context("PPX 节点缺少编号")?)?;
        let id = format!("ppx-proxy-{number}");
        ensure!(ids.insert(number, id.clone()).is_none(), "PPX 节点编号重复");
        let protocol = match p.attribute("type") {
            Some("SOCKS5") => ProxyProtocol::Socks5,
            // Proxifier's HTTPS type denotes an HTTP CONNECT proxy. It does
            // not request a TLS transport to the proxy server itself.
            Some("HTTPS") => ProxyProtocol::Http,
            _ => bail!("仅支持 PPX SOCKS5 与 HTTPS（HTTP CONNECT）节点"),
        };
        if let Some(options) = field(p, "Options")? {
            ensure!(options == "0", "无法转换 PPX 节点选项");
        }
        let host = field(p, "Address")?.context("PPX 节点缺少地址")?;
        let port = field(p, "Port")?
            .context("PPX 节点缺少端口")?
            .parse::<u16>()
            .context("PPX 端口无效")?;
        // Unlabelled PPX servers must keep the same identity after renumbering.
        let label = field(p, "Label")?.unwrap_or_else(|| format!("PPX {host}:{port}"));
        cfg.proxies
            .push(node(id, label, host, port, protocol, false));
    }
    Ok(ids)
}

fn action(elem: Node<'_, '_>, ids: &HashMap<u32, String>) -> Result<RuleAction> {
    ensure!(elem.attributes().len() == 1, "PPX 动作需要唯一类型");
    let text = scalar(elem)?;
    match elem.attribute("type") {
        Some("Direct") if text.is_empty() => Ok(RuleAction::Direct),
        Some("Block") if text.is_empty() => Ok(RuleAction::Block),
        Some("Proxy") => Ok(RuleAction::Proxy(
            ids.get(&proxy_id(text)?)
                .context("PPX 规则引用不存在的节点")?
                .clone(),
        )),
        _ => bail!("无法转换 PPX 动作或代理链"),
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
                "PPX 条件为空或含不支持的分隔符、排除项或引号"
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
    ensure!(
        !numeric,
        "PPX 不支持地址范围、非标准数字地址或纯数字域名，请明确使用 IP 或 CIDR"
    );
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
            ensure!(
                all.contains(suffix),
                "PPX 通配域名必须同时列出根域名，否则无法无损转换"
            );
            check_domain(suffix)?;
            rule.domains.push(format!(".{suffix}"));
        } else {
            ensure!(
                !t.starts_with('.') && !t.contains(['*', '?']),
                "不支持此 PPX 域名通配方式"
            );
            check_domain(t)?;
            if !all.contains(format!("*.{t}").as_str()) {
                rule.domains.push(t.clone());
            }
        }
    }
    ensure!(
        rule.cidrs.is_empty() || rule.domains.is_empty(),
        "PPX 同一条件中混用域名和 IP 无法保留原有或逻辑"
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
        _ => bail!("PPX 规则需要明确 enabled=true 或 false"),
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
    let doc = Document::parse_with_options(raw, options)
        .map_err(|_| anyhow!("PPX XML 无效、过大或含 DTD"))?;
    let root = doc.root_element();
    ensure!(root.has_tag_name("ProxifierProfile"), "缺少 PPX 根元素");
    container(
        root,
        &["version", "platform", "product_id", "product_minver"],
        &["ProxyList", "RuleList", "ChainList"],
    )?;
    ensure!(
        matches!(root.attribute("version"), None | Some("102")),
        "仅支持 PPX v102 路由子集"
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
        ensure!(default.is_none(), "PPX 默认规则必须位于末尾");
        let r = parse_rule(elem, i, &ids)
            .with_context(|| format!("第 {} 条 PPX 规则无法转换", i + 1))?;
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
    default.context("PPX 必须以启用且没有筛选条件的默认规则结束，无法推断默认动作")
}
