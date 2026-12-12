use super::RoutingRule;
use crate::TransportProtocol;
use anyhow::{bail, ensure, Context, Result};
use ipnet::IpNet;

fn plain(value: &str) -> Result<()> {
    ensure!(
        !value.is_empty()
            && value.trim() == value
            && !value.contains(['*', '?', ',', '!', '&'])
            && !value.chars().any(char::is_control),
        "Clash 条件为空或含歧义字符"
    );
    Ok(())
}

fn plain_name(name: &str) -> Result<()> {
    plain(name)?;
    ensure!(!name.contains(['/', '\\', ':']), "PROCESS-NAME 不支持路径");
    Ok(())
}

fn single_port(spec: &str) -> Result<()> {
    ensure!(
        spec.bytes().all(|b| b.is_ascii_digit()) && spec.parse::<u16>().is_ok_and(|p| p > 0),
        "Clash DST-PORT 子集只支持单个端口"
    );
    Ok(())
}

fn cidr_kind(spec: &str) -> Result<&'static str> {
    let net = spec.parse::<IpNet>().context("CIDR 无效")?;
    Ok(if net.addr().is_ipv4() {
        "IP-CIDR"
    } else {
        "IP-CIDR6"
    })
}

pub(super) fn read(r: &mut RoutingRule, kind: &str, value: &str, options: &[&str]) -> Result<()> {
    plain(value)?;
    if matches!(kind, "IP-CIDR" | "IP-CIDR6") {
        ensure!(
            options == ["no-resolve"] && cidr_kind(value)? == kind,
            "Clash CIDR 必须使用对应地址族及 no-resolve"
        );
        r.cidrs.push(value.to_owned());
        return Ok(());
    }
    ensure!(options.is_empty(), "Clash 规则附加选项不受支持");
    match kind {
        "PROCESS-NAME" => {
            plain_name(value)?;
            r.processes.push(value.to_string());
        }
        "DOMAIN" | "DOMAIN-SUFFIX" => {
            ensure!(!value.starts_with('.'), "Clash 域名条件不能以点号开始");
            r.domains.push(if kind == "DOMAIN" {
                value.to_owned()
            } else {
                format!(".{value}")
            });
        }
        "DOMAIN-KEYWORD" => r.domains.push(format!("*{value}*")),
        "DST-PORT" => {
            single_port(value)?;
            r.ports.push(value.to_owned());
        }
        "NETWORK" => {
            r.protocol = match value {
                "TCP" | "tcp" => TransportProtocol::Tcp,
                "UDP" | "udp" => TransportProtocol::Udp,
                _ => bail!("NETWORK 只支持 TCP 或 UDP"),
            }
        }
        _ => bail!("Clash 规则类型不受支持"),
    }
    Ok(())
}

pub(super) fn write(out: &mut Vec<String>, r: &RoutingRule, target: &str) -> Result<()> {
    ensure!(r.enabled, "Clash 无法保留已禁用规则");
    // Flatten OR within one selector only. Splitting a cross-field AND across
    // lines would make the first matching field sufficient to select the route.
    let conditions = [
        !r.processes.is_empty(),
        !r.domains.is_empty(),
        !r.cidrs.is_empty(),
        !r.ports.is_empty(),
        r.protocol != TransportProtocol::Any,
    ];
    ensure!(
        conditions.into_iter().filter(|v| *v).count() == 1,
        "Clash 子集仅支持单一条件类型，无法拆分组合条件或无条件规则"
    );
    for process in &r.processes {
        plain_name(process)?;
        out.push(format!("PROCESS-NAME,{process},{target}"));
    }
    for domain in &r.domains {
        let (kind, value) = if let Some(s) = domain
            .strip_prefix("*.")
            .or_else(|| domain.strip_prefix('.'))
        {
            ("DOMAIN-SUFFIX", s)
        } else if let Some(s) = domain.strip_prefix('*').and_then(|s| s.strip_suffix('*')) {
            ("DOMAIN-KEYWORD", s)
        } else {
            ("DOMAIN", domain.as_str())
        };
        plain(value)?;
        out.push(format!("{kind},{value},{target}"));
    }
    for cidr in &r.cidrs {
        out.push(format!("{},{cidr},{target},no-resolve", cidr_kind(cidr)?));
    }
    for port in &r.ports {
        single_port(port)?;
        out.push(format!("DST-PORT,{port},{target}"));
    }
    match r.protocol {
        TransportProtocol::Any => (),
        TransportProtocol::Tcp | TransportProtocol::Udp => {
            out.push(format!("NETWORK,{},{target}", r.protocol.label()))
        }
        _ => bail!("Clash 子集无法表示 QUIC 或 ICMP 限制"),
    }
    Ok(())
}
