use super::{AppConfig, ProxyProtocol, RoutingRule, RuleAction};
use crate::TransportProtocol;
use anyhow::{bail, ensure, Context, Result};
use std::collections::HashMap;
use std::fmt::Write;

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

fn write_action(out: &mut String, ids: &HashMap<&str, usize>, action: &RuleAction) -> Result<()> {
    match action {
        RuleAction::Direct => out.push_str("      <Action type=\"Direct\" />\n"),
        RuleAction::Block => out.push_str("      <Action type=\"Block\" />\n"),
        RuleAction::Proxy(id) => writeln!(
            out,
            "      <Action type=\"Proxy\">{}</Action>",
            ids.get(id.as_str()).context("PPX 代理引用无效")?
        )?,
        _ => bail!("PPX 无法表示自适应组或指定网卡"),
    }
    out.push_str("    </Rule>\n");
    Ok(())
}

fn write_selectors(out: &mut String, tag: &str, list: &[String]) -> Result<()> {
    if !list.is_empty() {
        ensure!(
            list.iter().all(|v| !v.contains([';', ',', '!', '"'])
                && v.trim() == v
                && !v.chars().any(char::is_control)),
            "PPX 条件包含分隔符、排除项、引号或多余空格"
        );
        writeln!(out, "      <{tag}>{}</{tag}>", escape(&list.join("; ")))?;
    }
    Ok(())
}

fn write_rule(out: &mut String, ids: &HashMap<&str, usize>, r: &RoutingRule) -> Result<()> {
    ensure!(
        r.protocol == TransportProtocol::Any,
        "PPX 子集无法保留传输协议限制"
    );
    ensure!(
        r.cidrs.is_empty() || r.domains.is_empty(),
        "PPX 无法保留域名和 CIDR 同时满足的条件"
    );
    ensure!(
        !r.enabled
            || !r.processes.is_empty()
            || !r.domains.is_empty()
            || !r.cidrs.is_empty()
            || !r.ports.is_empty(),
        "请使用默认动作表示 PPX 无条件规则"
    );
    ensure!(
        !r.name.trim().is_empty() && !r.name.chars().any(char::is_control),
        "PPX 规则名称无效"
    );
    writeln!(
        out,
        "    <Rule enabled=\"{}\">\n      <Name>{}</Name>",
        r.enabled,
        escape(&r.name)
    )?;
    write_selectors(out, "Applications", &r.processes)?;
    let mut targets = r.cidrs.clone();
    for domain in &r.domains {
        if let Some(suffix) = domain
            .strip_prefix("*.")
            .or_else(|| domain.strip_prefix('.'))
        {
            // PPX wildcard alone excludes the apex, so include both alternatives.
            targets.push(suffix.to_string());
            targets.push(format!("*.{suffix}"));
        } else {
            ensure!(
                !domain.contains('*') && domain.parse::<std::net::IpAddr>().is_err(),
                "PPX 无法表示域名关键字或数字地址域名"
            );
            targets.push(domain.clone());
        }
    }
    write_selectors(out, "Targets", &targets)?;
    write_selectors(out, "Ports", &r.ports)?;
    write_action(out, ids, &r.action)
}

pub(in crate::exchange) fn render(cfg: &AppConfig, rules: Vec<&RoutingRule>) -> Result<String> {
    let mut out=String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<ProxifierProfile version=\"102\" platform=\"Windows\" product_id=\"0\" product_minver=\"400\">\n  <ProxyList>\n");
    let mut ids = HashMap::new();
    for (i, p) in cfg.proxies.iter().enumerate() {
        let protocol = match p.protocol {
            ProxyProtocol::Socks5 => "SOCKS5",
            ProxyProtocol::Http => "HTTPS",
            _ => bail!("仅支持导出 SOCKS5 与 HTTP CONNECT 节点到 PPX"),
        };
        ensure!(!p.supports_udp, "PPX 子集不支持 UDP 节点，请使用原生格式");
        let id = i + 100;
        ids.insert(p.id.as_str(), id);
        writeln!(out,"    <Proxy id=\"{id}\" type=\"{protocol}\">\n      <Address>{}</Address>\n      <Port>{}</Port>\n      <Label>{}</Label>\n    </Proxy>",escape(&p.host),p.port,escape(&p.name))?;
    }
    out.push_str("  </ProxyList>\n  <RuleList>\n");
    for (i, r) in rules.iter().enumerate() {
        write_rule(&mut out, &ids, r)
            .with_context(|| format!("第 {} 条规则无法转换成 PPX", i + 1))?;
    }
    out.push_str("    <Rule enabled=\"true\">\n      <Name>Default</Name>\n");
    write_action(&mut out, &ids, &cfg.default_action)?;
    out.push_str("  </RuleList>\n</ProxifierProfile>\n");
    Ok(out)
}
