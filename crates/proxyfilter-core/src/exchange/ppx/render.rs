use super::{AppConfig, ProxyProtocol, RoutingRule, RuleAction};
use crate::issue::{Issue, Position};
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
            ids.get(id.as_str()).context(Issue::PpxTarget)?
        )?,
        _ => bail!(Issue::PpxRoute),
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
            Issue::PpxSeparators
        );
        writeln!(out, "      <{tag}>{}</{tag}>", escape(&list.join("; ")))?;
    }
    Ok(())
}

fn write_rule(out: &mut String, ids: &HashMap<&str, usize>, r: &RoutingRule) -> Result<()> {
    ensure!(r.protocol == TransportProtocol::Any, Issue::PpxProtocol);
    ensure!(!crate::rulesets::rule_uses_sets(r), Issue::ExtendedExport);
    ensure!(
        r.cidrs.is_empty() || r.domains.is_empty(),
        Issue::PpxCombined
    );
    ensure!(
        !r.enabled
            || !r.processes.is_empty()
            || !r.domains.is_empty()
            || !r.cidrs.is_empty()
            || !r.ports.is_empty(),
        Issue::PpxUnconditional
    );
    ensure!(
        !r.name.trim().is_empty() && !r.name.chars().any(char::is_control),
        Issue::PpxName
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
        let domain = domain.trim();
        let domain = domain.strip_suffix('.').unwrap_or(domain);
        if let Some(suffix) = domain
            .strip_prefix("*.")
            .or_else(|| domain.strip_prefix('.'))
        {
            // PPX wildcard alone excludes the apex, so include both alternatives.
            super::check_domain(suffix)?;
            // Proxifier's `*` also takes extra labels, so `name.*` has no equal.
            ensure!(!suffix.contains('*'), Issue::PpxKeyword);
            targets.push(suffix.to_string());
            targets.push(format!("*.{suffix}"));
        } else {
            super::check_domain(domain)?;
            ensure!(!domain.contains('*'), Issue::PpxKeyword);
            targets.push(domain.to_string());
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
            ProxyProtocol::Socks4a => "SOCKS4",
            ProxyProtocol::Http => "HTTPS",
            // TLS-to-proxy and Shadowsocks have no Proxifier representation.
            _ => bail!(Issue::PpxExport),
        };
        ensure!(!p.supports_udp, Issue::PpxUdp);
        let id = i + 100;
        ids.insert(p.id.as_str(), id);
        writeln!(out,"    <Proxy id=\"{id}\" type=\"{protocol}\">\n      <Address>{}</Address>\n      <Port>{}</Port>\n      <Label>{}</Label>",escape(&p.host),p.port,escape(&p.name))?;
        if p.has_credentials() {
            out.push_str("      <Authentication enabled=\"true\">\n");
            if let Some(user) = &p.username {
                writeln!(out, "        <Username>{}</Username>", escape(user))?;
            }
            if let Some(pass) = &p.password {
                writeln!(out, "        <Password>{}</Password>", escape(pass))?;
            }
            out.push_str("      </Authentication>\n");
        }
        out.push_str("    </Proxy>\n");
    }
    out.push_str("  </ProxyList>\n  <RuleList>\n");
    for (i, r) in rules.iter().enumerate() {
        write_rule(&mut out, &ids, r).context(Position::Rule(i + 1))?;
    }
    out.push_str("    <Rule enabled=\"true\">\n      <Name>Default</Name>\n");
    write_action(&mut out, &ids, &cfg.default_action)?;
    out.push_str("  </RuleList>\n</ProxifierProfile>\n");
    Ok(out)
}
