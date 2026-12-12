//! A routing subset with no DNS, TUN, listener policy, remote providers or groups.
mod selectors;
use super::{node, rule, AppConfig, ProxyProtocol, RoutingRule, RuleAction};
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
        "Clash 节点名为空或含特殊字符"
    );
    ensure!(
        !matches!(
            upper.as_str(),
            "DIRECT" | "REJECT" | "REJECT-DROP" | "PASS" | "GLOBAL" | "COMPATIBLE" | "MATCH"
        ) && seen.insert(upper),
        "Clash 节点名重复或使用保留字"
    );
    Ok(())
}

fn resolve(target: &str, ids: &HashMap<String, String>) -> Result<RuleAction> {
    match target {
        "DIRECT" => Ok(RuleAction::Direct),
        "REJECT" => Ok(RuleAction::Block),
        _ => Ok(RuleAction::Proxy(
            ids.get(target)
                .context("Clash 规则引用未知节点或策略组")?
                .clone(),
        )),
    }
}

pub(super) fn parse(raw: &str, cfg: &mut AppConfig) -> Result<RuleAction> {
    // A routing document needs neither YAML aliases nor tags. Forbid their
    // indicators before deserialization to bound expansion of untrusted input.
    ensure!(
        !raw.contains(['&', '*', '!']),
        "Clash 子集不接受 YAML 锚点、别名、标签或通配符"
    );
    let profile: Routing = serde_yaml_ng::from_str(raw)
        .map_err(|_| anyhow!("Clash YAML 格式有误或含不支持的字段，仅支持无认证节点和规则列表"))?;
    ensure!(
        !profile.allow_lan
            && profile
                .mode
                .as_deref()
                .is_none_or(|m| m.eq_ignore_ascii_case("rule")),
        "仅支持本机 Clash rule 模式"
    );
    let mut ids = HashMap::new();
    let mut seen = HashSet::new();
    for p in profile.proxies {
        check_name(&p.name, &mut seen)?;
        let protocol = match p.protocol.as_str() {
            "http" => ProxyProtocol::Http,
            "socks5" => ProxyProtocol::Socks5,
            _ => bail!("仅支持无认证的 Clash socks5 和 http 节点"),
        };
        let id = format!("clash-proxy-{}", ids.len() + 1);
        ids.insert(p.name.clone(), id.clone());
        cfg.proxies
            .push(node(id, p.name, p.server, p.port, protocol, p.udp));
    }
    let mut default = None;
    for (index, text) in profile.rules.iter().enumerate() {
        ensure!(default.is_none(), "MATCH 必须为 Clash 最后一条规则");
        ensure!(
            !text.chars().any(char::is_control),
            "Clash 规则不能包含控制字符"
        );
        let fields: Vec<&str> = text.splitn(5, ',').map(str::trim).collect();
        if let ["MATCH", target] = fields.as_slice() {
            default = Some(resolve(target, &ids)?);
            continue;
        }
        let [kind, value, target, options @ ..] = fields.as_slice() else {
            bail!("第 {} 条 Clash 规则缺少条件或动作", index + 1)
        };
        let mut r = rule("clash", index, resolve(target, &ids)?);
        selectors::read(&mut r, kind, value, options)
            .with_context(|| format!("第 {} 条 Clash 规则不受支持", index + 1))?;
        cfg.rules.push(r);
    }
    default.context("Clash 规则必须明确指定末尾 MATCH 动作")
}

fn target<'a>(action: &RuleAction, names: &HashMap<&str, &'a str>) -> Result<&'a str> {
    match action {
        RuleAction::Direct => Ok("DIRECT"),
        RuleAction::Block => Ok("REJECT"),
        RuleAction::Proxy(id) => names
            .get(id.as_str())
            .copied()
            .context("Clash 代理引用无效"),
        _ => bail!("Clash 子集不支持自适应组或指定网卡"),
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
            _ => bail!("Clash 子集仅支持 SOCKS5 与 HTTP CONNECT 节点"),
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
            .context("Clash 规则展开超过 8 MiB")?;
        selectors::write(&mut output.rules, r, name)
            .with_context(|| format!("第 {} 条规则无法转换到 Clash，请使用原生格式", index + 1))?;
    }
    output
        .rules
        .push(format!("MATCH,{}", target(&cfg.default_action, &names)?));
    serde_yaml_ng::to_string(&output).map_err(|_| anyhow!("Clash YAML 生成失败"))
}
