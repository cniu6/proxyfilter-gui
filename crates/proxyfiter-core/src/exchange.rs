use crate::config::{atomic_write, decode_json, decode_toml, AppConfig, MAX_PROFILE_BYTES};
use crate::model::{
    EngineMode, ProxyNode, ProxyProtocol, RoutingRule, RuleAction, TransportProtocol,
};
use anyhow::{anyhow, ensure, Result};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportFormat {
    Toml,
    Json,
    ProxifierPpx,
    ClashYaml,
}

impl ExportFormat {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Toml => "ProxyFiter 原生 (.toml)",
            Self::Json => "结构化配置 (.json)",
            Self::ProxifierPpx => "Proxifier 配置 (.ppx XML)",
            Self::ClashYaml => "Clash / Mihomo 规则 (.yaml)",
        }
    }

    pub fn extension(&self) -> &'static str {
        match self {
            Self::Toml => "toml",
            Self::Json => "json",
            Self::ProxifierPpx => "ppx",
            Self::ClashYaml => "yaml",
        }
    }

    pub fn default_filename(&self) -> &'static str {
        match self {
            Self::Toml => "proxyfiter-profile.toml",
            Self::Json => "proxyfiter-profile.json",
            Self::ProxifierPpx => "proxyfiter-export.ppx",
            Self::ClashYaml => "proxyfiter-clash-rules.yaml",
        }
    }
}

/// Generate a validated profile suitable for preview, clipboard or file export.
pub fn export_config_string(cfg: &AppConfig, format: ExportFormat) -> Result<String> {
    cfg.validate()?;
    let text = match format {
        ExportFormat::Toml => {
            toml::to_string_pretty(cfg).map_err(|_| anyhow!("配置无法导出为 TOML"))?
        }
        ExportFormat::Json => {
            serde_json::to_string_pretty(cfg).map_err(|_| anyhow!("配置无法导出为 JSON"))?
        }
        ExportFormat::ProxifierPpx => render_proxifier_ppx(cfg),
        ExportFormat::ClashYaml => render_clash_yaml(cfg),
    };
    ensure!(text.len() <= MAX_PROFILE_BYTES, "配置超过 8 MiB");
    Ok(text)
}

pub fn export_config_to_dir(
    cfg: &AppConfig,
    export_dir: impl AsRef<Path>,
    format: ExportFormat,
) -> Result<PathBuf> {
    let path = export_dir.as_ref().join(format.default_filename());
    let content = export_config_string(cfg, format)?;
    atomic_write(&path, content.as_bytes())?;
    Ok(path)
}

/// Parse an untrusted profile without writing a file or changing the live policy.
pub fn import_config_from_str(raw: &str, format: ExportFormat) -> Result<AppConfig> {
    ensure!(raw.len() <= MAX_PROFILE_BYTES, "配置超过 8 MiB");
    match format {
        ExportFormat::Toml => decode_toml(raw),
        ExportFormat::Json => decode_json(raw),
        ExportFormat::ProxifierPpx => parse_proxifier_ppx(raw),
        ExportFormat::ClashYaml => anyhow::bail!("Clash YAML 导入请先转换为 TOML/JSON 完整配置"),
    }
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn render_proxifier_ppx(cfg: &AppConfig) -> String {
    let mut out = String::new();
    out.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n");
    out.push_str("<ProxifierProfile version=\"102\" platform=\"Windows\" product_id=\"0\" product_minver=\"400\">\n");
    out.push_str("  <Options>\n");
    out.push_str("    <Resolve>\n");
    out.push_str("      <AutoModeDetection enabled=\"true\" />\n");
    out.push_str("      <ViaProxy enabled=\"true\" />\n");
    out.push_str("    </Resolve>\n");
    out.push_str("  </Options>\n");
    out.push_str("  <ProxyList>\n");
    for (idx, p) in cfg.proxies.iter().enumerate() {
        let ptype = match p.protocol {
            ProxyProtocol::Socks5 | ProxyProtocol::Shadowsocks => "SOCKS5",
            ProxyProtocol::Socks4a => "SOCKS4",
            ProxyProtocol::Http | ProxyProtocol::Https => "HTTPS",
        };
        out.push_str(&format!(
            "    <Proxy id=\"{}\" type=\"{}\">\n      <Address>{}</Address>\n      <Port>{}</Port>\n      <Label>{}</Label>\n    </Proxy>\n",
            100 + idx,
            ptype,
            xml_escape(&p.host),
            p.port,
            xml_escape(&p.name)
        ));
    }
    out.push_str("  </ProxyList>\n");
    out.push_str("  <RuleList>\n");
    for r in &cfg.rules {
        let action_type = match &r.action {
            RuleAction::Direct | RuleAction::DirectNic(_) => "Direct".to_string(),
            RuleAction::Block => "Block".to_string(),
            RuleAction::Proxy(id) => {
                let idx = cfg
                    .proxies
                    .iter()
                    .position(|p| &p.id == id)
                    .map(|i| 100 + i)
                    .unwrap_or(100);
                format!("Proxy:{idx}")
            }
            RuleAction::AdaptiveGroup { candidates, .. } => {
                let idx = candidates
                    .first()
                    .and_then(|id| cfg.proxies.iter().position(|p| &p.id == id))
                    .map(|i| 100 + i)
                    .unwrap_or(100);
                format!("Proxy:{idx}")
            }
        };
        let (act, target_id) = if let Some(pid) = action_type.strip_prefix("Proxy:") {
            ("Proxy", Some(pid))
        } else {
            (action_type.as_str(), None)
        };
        out.push_str(&format!(
            "    <Rule enabled=\"{}\">\n      <Name>{}</Name>\n",
            r.enabled,
            xml_escape(&r.name)
        ));
        if !r.processes.is_empty() {
            out.push_str(&format!(
                "      <Applications>{}</Applications>\n",
                xml_escape(&r.processes.join("; "))
            ));
        }
        if !r.domains.is_empty() || !r.cidrs.is_empty() {
            let mut targets = r.domains.clone();
            targets.extend(r.cidrs.clone());
            out.push_str(&format!(
                "      <Targets>{}</Targets>\n",
                xml_escape(&targets.join("; "))
            ));
        }
        if !r.ports.is_empty() {
            out.push_str(&format!(
                "      <Ports>{}</Ports>\n",
                xml_escape(&r.ports.join("; "))
            ));
        }
        if let Some(pid) = target_id {
            out.push_str(&format!("      <Action type=\"{act}\">{pid}</Action>\n"));
        } else {
            out.push_str(&format!("      <Action type=\"{act}\" />\n"));
        }
        out.push_str("    </Rule>\n");
    }
    out.push_str("  </RuleList>\n");
    out.push_str("</ProxifierProfile>\n");
    out
}

fn render_clash_yaml(cfg: &AppConfig) -> String {
    let mut out = String::new();
    out.push_str("# Exported by ProxyFiterGUI\n");
    out.push_str(&format!(
        "mixed-port: {}\n",
        cfg.mixed_listen_addr.split(':').nth(1).unwrap_or("17890")
    ));
    out.push_str("mode: rule\n");
    out.push_str("tun:\n  enable: true\n  stack: system\n");
    out.push_str(&format!(
        "  strict-route: {}\n",
        cfg.dns_and_leak.strict_route_anti_dns_leak
    ));
    out.push_str("proxies:\n");
    for p in &cfg.proxies {
        let ptype = match p.protocol {
            ProxyProtocol::Socks5 | ProxyProtocol::Socks4a => "socks5",
            ProxyProtocol::Http | ProxyProtocol::Https => "http",
            ProxyProtocol::Shadowsocks => "ss",
        };
        out.push_str(&format!(
            "  - name: \"{}\"\n    type: {}\n    server: {}\n    port: {}\n    udp: {}\n",
            p.name, ptype, p.host, p.port, p.supports_udp
        ));
    }
    out.push_str("rules:\n");
    for r in &cfg.rules {
        if !r.enabled {
            continue;
        }
        let target = match &r.action {
            RuleAction::Direct | RuleAction::DirectNic(_) => "DIRECT".to_string(),
            RuleAction::Block => "REJECT".to_string(),
            RuleAction::Proxy(id) => cfg
                .proxies
                .iter()
                .find(|p| &p.id == id)
                .map(|p| p.name.clone())
                .unwrap_or_else(|| "PROXY".to_string()),
            RuleAction::AdaptiveGroup { candidates, .. } => candidates
                .first()
                .and_then(|id| cfg.proxies.iter().find(|p| &p.id == id))
                .map(|p| p.name.clone())
                .unwrap_or_else(|| "PROXY".to_string()),
        };
        for proc_name in &r.processes {
            out.push_str(&format!("  - PROCESS-NAME,{proc_name},{target}\n"));
        }
        for dom in &r.domains {
            let clean = dom.trim_start_matches('.');
            out.push_str(&format!("  - DOMAIN-SUFFIX,{clean},{target}\n"));
        }
        for cidr in &r.cidrs {
            out.push_str(&format!("  - IP-CIDR,{cidr},{target},no-resolve\n"));
        }
    }
    out.push_str("  - MATCH,DIRECT\n");
    out
}

/// Lightweight parser importing `.ppx` Proxifier profiles (`<Proxy>` + `<Rule>` tags).
fn parse_proxifier_ppx(raw: &str) -> Result<AppConfig> {
    if !raw.contains("<ProxifierProfile") {
        anyhow::bail!("无效的 Proxifier .ppx XML 文件");
    }
    let mut cfg = AppConfig::default();
    let mut proxies = Vec::new();
    let mut rules = Vec::new();

    for (idx, chunk) in raw.split("<Proxy ").skip(1).enumerate() {
        let Some(end) = chunk.find("</Proxy>") else {
            continue;
        };
        let block = &chunk[..end];
        let host = extract_tag(block, "Address").unwrap_or_else(|| "127.0.0.1".to_string());
        let port = extract_tag(block, "Port")
            .and_then(|s| s.parse::<u16>().ok())
            .unwrap_or(10808);
        let label = extract_tag(block, "Label").unwrap_or_else(|| format!("PPX-Proxy-{}", idx + 1));
        let proto = if block.contains("HTTPS") {
            ProxyProtocol::Https
        } else if block.contains("SOCKS4") {
            ProxyProtocol::Socks4a
        } else {
            ProxyProtocol::Socks5
        };
        proxies.push(ProxyNode {
            id: format!("ppx-proxy-{}", idx + 1),
            name: label,
            protocol: proto,
            host,
            port,
            username: None,
            password: None,
            supports_udp: proto == ProxyProtocol::Socks5,
            bind_nic_id: None,
            latency_ms: None,
            healthy: true,
            tx_bytes: 0,
            rx_bytes: 0,
        });
    }

    for (idx, chunk) in raw.split("<Rule ").skip(1).enumerate() {
        let Some(end) = chunk.find("</Rule>") else {
            continue;
        };
        let block = &chunk[..end];
        let enabled = !chunk.starts_with("enabled=\"false\"");
        let name = extract_tag(block, "Name").unwrap_or_else(|| format!("PPX-Rule-{}", idx + 1));
        let processes = extract_tag(block, "Applications")
            .map(|s| split_semicolon(&s))
            .unwrap_or_default();
        let targets = extract_tag(block, "Targets")
            .map(|s| split_semicolon(&s))
            .unwrap_or_default();
        let ports = extract_tag(block, "Ports")
            .map(|s| split_semicolon(&s))
            .unwrap_or_default();

        let mut domains = Vec::new();
        let mut cidrs = Vec::new();
        for t in targets {
            if t.contains('/') || t.parse::<std::net::IpAddr>().is_ok() {
                cidrs.push(if t.contains('/') {
                    t
                } else if t.contains(':') {
                    format!("{t}/128")
                } else {
                    format!("{t}/32")
                });
            } else {
                domains.push(t);
            }
        }

        let action = if block.contains("type=\"Block\"") {
            RuleAction::Block
        } else if block.contains("type=\"Direct\"") {
            RuleAction::Direct
        } else if let Some(first) = proxies.first() {
            RuleAction::Proxy(first.id.clone())
        } else {
            RuleAction::Direct
        };

        rules.push(RoutingRule {
            id: format!("ppx-rule-{}", idx + 1),
            name,
            enabled,
            priority: 900 - (idx as i32 * 10),
            processes,
            domains,
            cidrs,
            ports,
            protocol: TransportProtocol::Any,
            preferred_engine: Some(EngineMode::WinDivert),
            action,
            anti_cheat_safe: true,
            hit_count: 0,
        });
    }

    if !proxies.is_empty() {
        cfg.proxies = proxies;
    }
    if !rules.is_empty() {
        cfg.rules = rules;
    }
    Ok(cfg)
}

fn extract_tag(block: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start = block.find(&open)? + open.len();
    let end = block[start..].find(&close)? + start;
    Some(block[start..end].trim().to_string())
}

fn split_semicolon(s: &str) -> Vec<String> {
    s.split([';', ','])
        .map(|part| part.trim().to_string())
        .filter(|part| !part.is_empty())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_export_and_import_ppx_and_toml() {
        let cfg = decode_json(r#"{
            "proxies":[{"id":"p","name":"A","host":"127.0.0.1","port":1080,"protocol":"Socks5","supports_udp":false}],
            "rules":[{"id":"r","name":"Test","priority":2,"enabled":true,"processes":["editor.exe"],"domains":[],"ports":[],"cidrs":[],"protocol":"Any","action":{"Proxy":"p"}}]
        }"#).unwrap();
        let toml_text = export_config_string(&cfg, ExportFormat::Toml).unwrap();
        let parsed = import_config_from_str(&toml_text, ExportFormat::Toml).unwrap();
        assert_eq!(parsed.rules.len(), cfg.rules.len());

        let ppx_text = export_config_string(&cfg, ExportFormat::ProxifierPpx).unwrap();
        assert!(ppx_text.contains("<ProxifierProfile"));
        let imported_ppx = import_config_from_str(&ppx_text, ExportFormat::ProxifierPpx).unwrap();
        assert!(!imported_ppx.rules.is_empty());
        assert!(!imported_ppx.proxies.is_empty());

        let yaml_text = export_config_string(&cfg, ExportFormat::ClashYaml).unwrap();
        assert!(yaml_text.contains("strict-route: true"));
        assert!(yaml_text.contains("PROCESS-NAME"));
    }
}
