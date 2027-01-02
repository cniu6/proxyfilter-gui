use super::RoutingRule;
use crate::issue::Issue;
use crate::rulesets::{valid_name, SetTerm};
use crate::TransportProtocol;
use anyhow::{bail, ensure, Context, Result};
use ipnet::IpNet;

fn plain(value: &str) -> Result<()> {
    ensure!(
        !value.is_empty()
            && value.trim() == value
            && !value.contains(['*', '?', ',', '!', '&'])
            && !value.chars().any(char::is_control),
        Issue::ClashTerm
    );
    Ok(())
}

fn plain_name(name: &str) -> Result<()> {
    plain(name)?;
    ensure!(!name.contains(['/', '\\', ':']), Issue::ClashProcess);
    Ok(())
}

fn single_port(spec: &str) -> Result<()> {
    ensure!(
        spec.bytes().all(|b| b.is_ascii_digit()) && spec.parse::<u16>().is_ok_and(|p| p > 0),
        Issue::ClashPort
    );
    Ok(())
}

fn cidr_kind(spec: &str) -> Result<&'static str> {
    let net = spec.parse::<IpNet>().context(Issue::Network)?;
    Ok(if net.addr().is_ipv4() {
        "IP-CIDR"
    } else {
        "IP-CIDR6"
    })
}

pub(super) fn read(r: &mut RoutingRule, kind: &str, value: &str, options: &[&str]) -> Result<()> {
    // Set codes may hold `!`, as in `geolocation-!cn`.
    match kind {
        "GEOSITE" => {
            ensure!(options.is_empty(), Issue::ClashOptions);
            let term = format!("geosite:{value}");
            ensure!(
                matches!(SetTerm::parse(&term), Some(Some(_))),
                Issue::ClashRule
            );
            r.domains.push(term);
            return Ok(());
        }
        "GEOIP" => {
            // As for IP-CIDR: a rule here never resolves a name to test it.
            ensure!(
                options == ["no-resolve"] && valid_name(value),
                Issue::ClashCidr
            );
            let code = if value.eq_ignore_ascii_case("lan") {
                "private"
            } else {
                value
            };
            r.cidrs.push(format!("geoip:{code}"));
            return Ok(());
        }
        _ => {}
    }
    plain(value)?;
    if matches!(kind, "IP-CIDR" | "IP-CIDR6") {
        ensure!(
            options == ["no-resolve"] && cidr_kind(value)? == kind,
            Issue::ClashCidr
        );
        r.cidrs.push(value.to_owned());
        return Ok(());
    }
    ensure!(options.is_empty(), Issue::ClashOptions);
    match kind {
        "PROCESS-NAME" => {
            plain_name(value)?;
            r.processes.push(value.to_string());
        }
        "DOMAIN" | "DOMAIN-SUFFIX" => {
            ensure!(!value.starts_with('.'), Issue::ClashDomain);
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
            r.protocol = if value.eq_ignore_ascii_case("tcp") {
                TransportProtocol::Tcp
            } else if value.eq_ignore_ascii_case("udp") {
                TransportProtocol::Udp
            } else {
                bail!(Issue::ClashNetwork);
            }
        }
        _ => bail!(Issue::ClashRule),
    }
    Ok(())
}

pub(super) fn write(out: &mut Vec<String>, r: &RoutingRule, target: &str) -> Result<()> {
    ensure!(r.enabled, Issue::ClashDisabled);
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
        Issue::ClashCombination
    );
    for process in &r.processes {
        plain_name(process)?;
        out.push(format!("PROCESS-NAME,{process},{target}"));
    }
    for domain in &r.domains {
        let domain = domain.trim();
        match SetTerm::parse(domain) {
            Some(Some(SetTerm::GeoSite { .. })) => {
                let (_, code) = domain.split_once(':').context(Issue::ClashRule)?;
                out.push(format!("GEOSITE,{code},{target}"));
                continue;
            }
            // A subscribed list lives on this computer only.
            Some(_) => bail!(Issue::ClashRule),
            None => {}
        }
        let domain = domain.strip_suffix('.').unwrap_or(domain);
        let (kind, value) = if let Some(s) = domain
            .strip_prefix("*.")
            .or_else(|| domain.strip_prefix('.'))
        {
            ("DOMAIN-SUFFIX", s)
        } else if let Some(s) = domain.strip_prefix('*').and_then(|s| s.strip_suffix('*')) {
            ("DOMAIN-KEYWORD", s)
        } else {
            ("DOMAIN", domain)
        };
        plain(value)?;
        out.push(format!("{kind},{value},{target}"));
    }
    for cidr in &r.cidrs {
        if let Some(Some(SetTerm::GeoIp(code))) = SetTerm::parse(cidr) {
            out.push(format!("GEOIP,{code},{target},no-resolve"));
            continue;
        }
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
        _ => bail!(Issue::ClashTransport),
    }
    Ok(())
}
