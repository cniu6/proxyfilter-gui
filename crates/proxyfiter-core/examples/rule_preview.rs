//! Offline preview. No DNS, process inspection, listener or writes.
//! cargo run -p proxyfiter-core --example rule_preview
//! cargo run -p proxyfiter-core --example rule_preview -- profile.toml editor.exe example.org 443 tcp
use anyhow::{bail, ensure, Context, Result};
use proxyfiter_core::{
    import_config_from_str, rules::validate_rules, ExportFormat, FlowQuery, RoutingRule,
    RuleAction, RuleEngine, TransportProtocol,
};
use std::{env, fs, net::IpAddr, path::Path};

const USAGE: &str = "rule_preview [PROFILE.toml|PROFILE.json PROCESS_OR_PATH HOST PORT tcp|udp|quic [KNOWN_IP]]\nUse - for unknown process. Supplying no arguments runs an in-memory example.";

fn fixture() -> RuleEngine {
    let rule = RoutingRule {
        id: "preview-only".into(),
        name: "Offline example".into(),
        enabled: true,
        priority: 100,
        processes: vec!["edit*.exe".into()],
        domains: vec![".example.org".into()],
        cidrs: Vec::new(),
        ports: vec!["443".into()],
        protocol: TransportProtocol::Tcp,
        preferred_engine: None,
        action: RuleAction::Block,
        anti_cheat_safe: false,
        hit_count: 0,
    };
    RuleEngine::new(vec![rule], vec![], RuleAction::Direct)
}

fn load(path: &str) -> Result<RuleEngine> {
    let format = match Path::new(path).extension().and_then(|ext| ext.to_str()) {
        Some("toml") => ExportFormat::Toml,
        Some("json") => ExportFormat::Json,
        _ => bail!("expected .toml or .json profile"),
    };
    let text = fs::read_to_string(path).context("cannot read profile")?;
    // Parser diagnostics can carry source lines, including credentials.
    let cfg = import_config_from_str(&text, format)
        .map_err(|_| anyhow::anyhow!("invalid or unsupported profile"))?;
    validate_rules(&cfg.rules, &cfg.proxies, &cfg.default_action)?;
    Ok(RuleEngine::new(cfg.rules, cfg.proxies, cfg.default_action))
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
            port.parse::<u16>()?,
            proto.as_str(),
            rest.first().map(|s| s.parse::<IpAddr>()).transpose()?,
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
        "KNOWN_IP applies to a domain only"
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
        "preview changed live counts"
    );
    println!(
        "offline rule={:?} action={:?} evaluation={}ns hits=unchanged",
        result.rule_id, result.action, result.eval_ns
    );
    Ok(())
}
