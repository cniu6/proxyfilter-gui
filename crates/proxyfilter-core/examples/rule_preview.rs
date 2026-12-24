//! Offline preview. No DNS, process inspection, listener or writes.
//! cargo run -p proxyfilter-core --example rule_preview
//! cargo run -p proxyfilter-core --example rule_preview -- profile.toml editor.exe example.org 443 tcp
use anyhow::{bail, ensure, Context, Result};
use proxyfilter_core::{
    import_config_from_str, rules::validate_routing, ExportFormat, FlowQuery, RoutingRule,
    RuleAction, RuleEngine, TransportProtocol,
};
use std::{env, fs, net::IpAddr, path::Path};

const USAGE: &str = "rule_preview [配置.toml|配置.json 进程名或路径 目标主机 端口 tcp|udp|quic [已知目标IP]]\n进程未知时用 -。不传参数可运行内存示例。试算不联网、不解析 DNS，也不累计命中。";

fn fixture() -> RuleEngine {
    let rule = RoutingRule {
        id: "preview-only".into(),
        name: "离线示例".into(),
        enabled: true,
        priority: 100,
        processes: vec!["edit*.exe".into()],
        domains: vec![".example.org".into()],
        cidrs: Vec::new(),
        ports: vec!["443".into()],
        protocol: TransportProtocol::Tcp,
        action: RuleAction::Block,
        via_nic: None,
        nic_missing_policy: Default::default(),
        udp_action: None,
        udp_egress: None,
        match_any_host: false,
        group: None,
        tags: vec![],
        hit_count: 0,
    };
    RuleEngine::new(vec![rule], vec![], RuleAction::Direct)
}

fn load(path: &str) -> Result<RuleEngine> {
    let format = match Path::new(path).extension().and_then(|ext| ext.to_str()) {
        Some("toml") => ExportFormat::Toml,
        Some("json") => ExportFormat::Json,
        _ => bail!("仅支持 .toml 或 .json 配置"),
    };
    let text = fs::read_to_string(path).context("无法读取配置")?;
    // Parser diagnostics can carry source lines, including credentials.
    let cfg = import_config_from_str(&text, format)
        .map_err(|_| anyhow::anyhow!("配置无效或含不支持的选项"))?;
    validate_routing(
        &cfg.rules,
        &cfg.proxies,
        &cfg.proxy_groups,
        &cfg.default_action,
    )?;
    Ok(RuleEngine::new_with_policy(
        cfg.rules,
        cfg.proxies,
        cfg.proxy_groups,
        cfg.default_action,
        proxyfilter_core::DefaultRulePolicy {
            enabled: cfg.default_rule_enabled,
            priority: cfg.default_rule_priority,
        },
    ))
}

fn main() -> Result<()> {
    let args: Vec<_> = env::args().skip(1).collect();
    if matches!(args.first().map(String::as_str), Some("-h" | "--help")) {
        println!("{USAGE}");
        return Ok(());
    }
    let (engine, process, host, port, proto, ip) = match args.as_slice() {
        [] => (
            fixture(),
            "Editor.exe",
            "files.example.org",
            443,
            "tcp",
            None,
        ),
        [path, process, host, port, proto, rest @ ..] if rest.len() <= 1 => (
            load(path)?,
            process.as_str(),
            host.as_str(),
            port.parse::<u16>()
                .context("端口应为 1 到 65535 之间的整数")?,
            proto.as_str(),
            rest.first()
                .map(|s| s.parse::<IpAddr>())
                .transpose()
                .context("已知目标 IP 格式无效")?,
        ),
        _ => bail!("{USAGE}"),
    };
    ensure!(port > 0 && !host.is_empty(), "{USAGE}");
    let protocol = match proto.to_ascii_lowercase().as_str() {
        "tcp" => TransportProtocol::Tcp,
        "udp" => TransportProtocol::Udp,
        "quic" => TransportProtocol::Quic,
        _ => bail!("{USAGE}"),
    };
    let literal = host.parse::<IpAddr>().ok();
    ensure!(
        literal.is_none() || ip.is_none(),
        "仅当目标主机是域名时，才需额外指定已知目标 IP"
    );
    let query = FlowQuery {
        process_name: if process == "-" { "" } else { process },
        process_path: "",
        dst_domain: literal.is_none().then_some(host),
        dst_ip: literal.or(ip),
        dst_port: port,
        protocol,
    };
    let before = engine.hit_snapshot();
    let result = engine.preview(&query);
    ensure!(
        before == engine.hit_snapshot(),
        "试算意外更改了规则命中计数"
    );
    println!(
        "离线试算：规则={:?} 动作={:?} 耗时={}ns 命中计数未变 (hits=unchanged)",
        result.rule_id, result.action, result.eval_ns
    );
    Ok(())
}
