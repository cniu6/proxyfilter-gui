//! Always-on, compact-JSON CLI subcommands for automation and Agent workflows.
//!
//! Safety boundaries:
//! - Never prints proxy passwords, usernames, passphrases, or raw auth fields.
//! - Never accepts literal passwords or passphrases in argv; use
//!   `--password-env`, `--password-file`, `--ipsec-psk-env`, `--ipsec-psk-file`
//!   or `PROXYFILTER_PASSPHRASE_FILE`.
//! - Compiles identically with or without the `desktop` feature.

use crate::i18n::{self, cli as tr, Locale};
use crate::ipc::{self, Failure};
use crate::problem::Problem;
use anyhow::{anyhow, bail, ensure, Context, Result};
use proxyfilter_core::ipc::{codes, Reply, Request, MAX_CONNECTION_RECORDS, MAX_LOG_ENTRIES};
use proxyfilter_core::{
    decode_bundle, encode_bundle, BundleProfile, CompiledRuleSnapshot, ConfigBundle,
    DefaultRulePolicy, EngineMode, FlowQuery, PersistenceStore, PortProtocol, ProfileLibrary,
    ProxyNode, ProxyPort, ProxyProtocol, RoutingRule, RuleAction, ShadowsocksCipher, Tables,
    TransportProtocol, MAX_BUNDLE_BYTES, MAX_CREDENTIAL_BYTES, MAX_PROFILES,
    MAX_PROFILE_NAME_CHARS,
};
use proxyfilter_engine::wifi;
use proxyfilter_engine::{capture_app_snapshot, EngineRegistry};
use serde_json::{json, Value};
use std::ffi::OsString;
use std::io::Read;
use std::net::{IpAddr, SocketAddr, TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use zeroize::Zeroizing;

/// Subcommand names recognized by `core::cli` and `is_console_invocation`.
pub(crate) const SUBCOMMANDS: &[&str] = &[
    "status",
    "engine",
    "rules",
    "proxies",
    "ports",
    "profiles",
    "connections",
    "logs",
    "hits",
    "wifi",
    "tools",
    "scripts",
    "config",
    "web",
    "encryption",
    "autostart",
    "rule-data",
    "prompt",
    "run",
];

/// Signals `main` that a structured JSON error was already written to stderr.
#[derive(Debug)]
pub(crate) struct JsonExit(pub(crate) u8);

impl std::fmt::Display for JsonExit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "cli exited with code {}", self.0)
    }
}

impl std::error::Error for JsonExit {}

#[derive(Debug)]
struct RemoteIpcError {
    code: String,
    problem: Problem,
}

impl std::fmt::Display for RemoteIpcError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Display::fmt(&self.problem, f)
    }
}

impl std::error::Error for RemoteIpcError {}

fn is_valid_pf_code(code: &str) -> bool {
    code.len() == 6 && code.starts_with("PF") && code[2..].bytes().all(|b| b.is_ascii_digit())
}

/// Print a compact JSON error line to stderr and return a `JsonExit` error.
pub(crate) fn json_exit(error: &anyhow::Error) -> anyhow::Error {
    let (code, message) = if let Some(remote) = error
        .chain()
        .find_map(|cause| cause.downcast_ref::<RemoteIpcError>())
    {
        (remote.code.as_str(), remote.problem.to_string())
    } else {
        let problem = Problem::from_error(error);
        (problem.code(), problem.to_string())
    };
    let payload = json!({
        "ok": false,
        "code": code,
        "error": message,
    });
    eprintln!("{payload}");
    JsonExit(ipc::exit_status(code)).into()
}

/// A parsed CLI subcommand invocation.
pub(crate) struct CliCommand {
    pub(crate) data_dir: PathBuf,
    pub(crate) data_dir_given: bool,
    pub(crate) action: CliAction,
}

pub(crate) enum CliAction {
    Status,
    Engine(EngineAction),
    Rules(RulesAction),
    Proxies(ProxiesAction),
    Ports(PortsAction),
    Profiles(ProfilesAction),
    Connections { limit: usize },
    Logs { limit: usize },
    Hits,
    Wifi(WifiAction),
    Tools(ToolsAction),
    Scripts(ScriptsAction),
    Config(ConfigAction),
    Web(crate::web::cli::WebAction),
    EncryptionStatus,
    Autostart(AutostartAction),
    RuleData(RuleDataAction),
    Prompt { lang: Option<String> },
}

/// `proxyfilter rule-data`: the files behind `geosite:`, `geoip:` and `list:`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum RuleDataAction {
    Status,
    Update { proxy: String },
}

/// `proxyfilter autostart`: the command line's side of the one "start with the
/// computer" switch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AutostartAction {
    Status,
    On,
    Off,
}

pub(crate) enum EngineAction {
    Start,
    Stop,
    Restart,
    Reload,
    List,
    Mode(EngineMode),
}

pub(crate) enum RulesAction {
    List,
    Add(RuleAddArgs),
    Enable(String),
    Disable(String),
    Remove(String),
    Test(RuleTestArgs),
}

pub(crate) struct RuleAddArgs {
    name: Option<String>,
    domains: Vec<String>,
    processes: Vec<String>,
    cidrs: Vec<String>,
    ports: Vec<String>,
    protocol: TransportProtocol,
    action: RuleAction,
    priority: i32,
    via_nic: Option<String>,
    enabled: bool,
    group: Option<String>,
    tags: Vec<String>,
    match_any_host: bool,
}

pub(crate) struct RuleTestArgs {
    domain: Option<String>,
    ip: Option<IpAddr>,
    port: u16,
    protocol: TransportProtocol,
    process: String,
    path: String,
}

pub(crate) enum ProxiesAction {
    List,
    Add(Box<ProxyAddArgs>),
    Remove(String),
    Test(String),
}

pub(crate) struct ProxyAddArgs {
    name: String,
    protocol: ProxyProtocol,
    host: String,
    port: u16,
    username: Option<String>,
    password_env: Option<String>,
    password_file: Option<PathBuf>,
    psk_env: Option<String>,
    psk_file: Option<PathBuf>,
    cipher: Option<ShadowsocksCipher>,
    tls_skip_verify: bool,
    tls_fragment: bool,
    supports_udp: Option<bool>,
    bind_nic_id: Option<String>,
    tags: Vec<String>,
}

pub(crate) enum PortsAction {
    List,
    Add(PortAddArgs),
    Enable(String),
    Disable(String),
    Remove(String),
}

pub(crate) struct PortAddArgs {
    name: String,
    listen_addr: String,
    protocol: PortProtocol,
    proxy_id: Option<String>,
    follow_rules: Option<bool>,
    listen_nic_id: Option<String>,
    outbound_nic_id: Option<String>,
    allowed_clients: Vec<String>,
    enabled: bool,
}

pub(crate) enum ProfilesAction {
    List,
    Switch(String),
    Create(String),
    Delete(String),
}

pub(crate) enum WifiAction {
    Status,
    Connect {
        adapter_id: String,
        network_id: String,
    },
    Disconnect {
        adapter_id: String,
    },
}

pub(crate) enum ToolsAction {
    Ports {
        filter: Option<String>,
        limit: usize,
    },
    Dns {
        host: String,
    },
    Ping {
        target: String,
    },
}

pub(crate) enum ConfigAction {
    Show,
    Validate,
    Export(PathBuf),
    Import(PathBuf),
}

pub(crate) enum ScriptsAction {
    Status,
    List,
    Enable(Option<String>),
    Disable(Option<String>),
    Add(ScriptAddArgs),
    Remove(String),
    Run(String),
}

pub(crate) struct ScriptAddArgs {
    name: String,
    shell: crate::core::startup_scripts::ScriptShell,
    content: Option<String>,
    file: Option<PathBuf>,
    working_dir: Option<String>,
    delay_secs: u16,
    timeout_secs: u16,
    enabled: bool,
}

const UNKNOWN: Problem = Problem::new(tr::unknown_option, "PF1105");
const DUPLICATE_DIR: Problem = Problem::new(tr::duplicate_dir, "PF1101");
const MISSING_DIR: Problem = Problem::new(tr::missing_dir, "PF1102");
const DEFAULT_PING_TARGET: &str = "baidu.com:80";
const TCP_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_UI_PREFS_BYTES: usize = 64 * 1024;
const MAX_DNS_RESULTS: usize = 16;

fn next_str(iter: &mut std::vec::IntoIter<OsString>) -> Result<String> {
    let raw = iter.next().context(UNKNOWN)?;
    raw.into_string().map_err(|_| anyhow!(UNKNOWN))
}

fn next_os(iter: &mut std::vec::IntoIter<OsString>) -> Result<OsString> {
    iter.next().context(UNKNOWN)
}

fn parse_limit(raw: &str, default_max: usize) -> Result<usize> {
    let n = raw.parse::<usize>().map_err(|_| anyhow!(UNKNOWN))?;
    ensure!(n >= 1, UNKNOWN);
    Ok(n.min(default_max))
}

fn parse_engine_mode(raw: &str) -> Result<EngineMode> {
    let key = raw.trim().to_ascii_lowercase();
    let mode = match key.as_str() {
        "tun" => EngineMode::Tun,
        "mixed" | "mixedinbound" | "mixed-inbound" | "mixed_inbound" => EngineMode::MixedInbound,
        "windivert" | "win-divert" | "win_divert" => EngineMode::WinDivert,
        "wfp" | "wfp-fw" | "wfpfirewall" | "wfp-firewall" | "wfp_firewall" => {
            EngineMode::WfpFirewall
        }
        "ndis" | "winpkfilter" | "ndisfilter" | "ndis-filter" | "ndis_filter" => {
            EngineMode::NdisFilter
        }
        "gateway" | "lan-gateway" | "tproxy" => EngineMode::Gateway,
        "nft" | "nftables" | "nftredirect" | "nft-redirect" | "nft_redirect" => {
            EngineMode::NftRedirect
        }
        "ebpf" | "ebpfredirect" | "ebpf-redirect" | "ebpf_redirect" => EngineMode::EbpfRedirect,
        "pf" | "pfredirect" | "pf-redirect" | "pf_redirect" => EngineMode::PfRedirect,
        "ne" | "networkextension" | "network-extension" | "network_extension" => {
            EngineMode::NetworkExtension
        }
        _ => bail!(UNKNOWN),
    };
    Ok(mode)
}

fn parse_transport(raw: &str) -> Result<TransportProtocol> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "tcp" => Ok(TransportProtocol::Tcp),
        "udp" => Ok(TransportProtocol::Udp),
        "quic" => Ok(TransportProtocol::Quic),
        "icmp" => Ok(TransportProtocol::Icmp),
        "any" => Ok(TransportProtocol::Any),
        _ => bail!(UNKNOWN),
    }
}

fn parse_rule_action(raw: &str) -> Result<RuleAction> {
    let trimmed = raw.trim();
    if trimmed.eq_ignore_ascii_case("direct") {
        return Ok(RuleAction::Direct);
    }
    if trimmed.eq_ignore_ascii_case("block") {
        return Ok(RuleAction::Block);
    }
    if let Some(id) = trimmed
        .strip_prefix("proxy:")
        .or_else(|| trimmed.strip_prefix("PROXY:"))
    {
        ensure!(!id.trim().is_empty(), UNKNOWN);
        return Ok(RuleAction::Proxy(id.trim().to_owned()));
    }
    if let Some(nic) = trimmed
        .strip_prefix("direct-nic:")
        .or_else(|| trimmed.strip_prefix("directnic:"))
    {
        ensure!(!nic.trim().is_empty(), UNKNOWN);
        return Ok(RuleAction::DirectNic(nic.trim().to_owned()));
    }
    bail!(UNKNOWN)
}

fn parse_proxy_protocol(raw: &str) -> Result<ProxyProtocol> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "socks5" => Ok(ProxyProtocol::Socks5),
        "socks4a" | "socks4" => Ok(ProxyProtocol::Socks4a),
        "http" => Ok(ProxyProtocol::Http),
        "https" => Ok(ProxyProtocol::Https),
        "shadowsocks" | "ss" => Ok(ProxyProtocol::Shadowsocks),
        "l2tp" => Ok(ProxyProtocol::L2tp),
        "pptp" => Ok(ProxyProtocol::Pptp),
        _ => bail!(UNKNOWN),
    }
}

fn parse_port_protocol(raw: &str) -> Result<PortProtocol> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "mixed" => Ok(PortProtocol::Mixed),
        "http" => Ok(PortProtocol::Http),
        "socks" | "socks5" => Ok(PortProtocol::Socks),
        _ => bail!(UNKNOWN),
    }
}

fn take_global_data_dir(
    flag: &str,
    iter: &mut std::vec::IntoIter<OsString>,
    data_dir: &mut Option<PathBuf>,
) -> Result<bool> {
    if let Some(val) = flag.strip_prefix("--data-dir=") {
        ensure!(data_dir.is_none(), DUPLICATE_DIR);
        ensure!(!val.is_empty() && !val.starts_with('-'), MISSING_DIR);
        *data_dir = Some(PathBuf::from(val));
        return Ok(true);
    }
    if flag != "--data-dir" {
        return Ok(false);
    }
    ensure!(data_dir.is_none(), DUPLICATE_DIR);
    let path = iter.next().context(MISSING_DIR)?;
    ensure!(
        !path.is_empty() && !path.to_string_lossy().starts_with('-'),
        MISSING_DIR
    );
    *data_dir = Some(PathBuf::from(path));
    Ok(true)
}

fn parse_limit_command(
    iter: &mut std::vec::IntoIter<OsString>,
    data_dir: &mut Option<PathBuf>,
    default_limit: usize,
    max_limit: usize,
) -> Result<usize> {
    let mut limit = default_limit;
    while let Some(arg) = iter.next() {
        let s = arg.to_str().ok_or(UNKNOWN)?;
        if take_global_data_dir(s, iter, data_dir)? {
            continue;
        }
        match s {
            "--limit" => limit = parse_limit(&next_str(iter)?, max_limit)?,
            _ => bail!(UNKNOWN),
        }
    }
    Ok(limit)
}

fn expect_end(
    iter: &mut std::vec::IntoIter<OsString>,
    data_dir: &mut Option<PathBuf>,
) -> Result<()> {
    while let Some(arg) = iter.next() {
        let s = arg.to_str().ok_or(UNKNOWN)?;
        if !take_global_data_dir(s, iter, data_dir)? {
            bail!(UNKNOWN);
        }
    }
    Ok(())
}

fn next_value_skip_dir(
    iter: &mut std::vec::IntoIter<OsString>,
    data_dir: &mut Option<PathBuf>,
) -> Result<String> {
    loop {
        let arg = next_str(iter)?;
        if take_global_data_dir(&arg, iter, data_dir)? {
            continue;
        }
        return Ok(arg);
    }
}

fn next_path_skip_dir(
    iter: &mut std::vec::IntoIter<OsString>,
    data_dir: &mut Option<PathBuf>,
) -> Result<PathBuf> {
    loop {
        let arg = next_os(iter)?;
        if let Some(s) = arg.to_str() {
            if take_global_data_dir(s, iter, data_dir)? {
                continue;
            }
        }
        return Ok(PathBuf::from(arg));
    }
}

/// Parse a subcommand invocation (global `--data-dir` already extracted if before subcommand).
pub(crate) fn parse_command(
    sub: &str,
    rest: Vec<OsString>,
    mut data_dir: Option<PathBuf>,
) -> Result<CliCommand> {
    let mut iter = rest.into_iter();
    let action = match sub {
        "status" => {
            expect_end(&mut iter, &mut data_dir)?;
            CliAction::Status
        }
        "hits" => {
            expect_end(&mut iter, &mut data_dir)?;
            CliAction::Hits
        }
        "connections" => CliAction::Connections {
            limit: parse_limit_command(&mut iter, &mut data_dir, 50, MAX_CONNECTION_RECORDS)?,
        },
        "logs" => CliAction::Logs {
            limit: parse_limit_command(&mut iter, &mut data_dir, 50, MAX_LOG_ENTRIES)?,
        },
        "engine" => {
            let op = next_value_skip_dir(&mut iter, &mut data_dir)?;
            let sub_act = match op.as_str() {
                "start" => {
                    expect_end(&mut iter, &mut data_dir)?;
                    EngineAction::Start
                }
                "stop" => {
                    expect_end(&mut iter, &mut data_dir)?;
                    EngineAction::Stop
                }
                "restart" => {
                    expect_end(&mut iter, &mut data_dir)?;
                    EngineAction::Restart
                }
                "reload" => {
                    expect_end(&mut iter, &mut data_dir)?;
                    EngineAction::Reload
                }
                "list" => {
                    expect_end(&mut iter, &mut data_dir)?;
                    EngineAction::List
                }
                "mode" => {
                    let mode_raw = next_value_skip_dir(&mut iter, &mut data_dir)?;
                    expect_end(&mut iter, &mut data_dir)?;
                    EngineAction::Mode(parse_engine_mode(&mode_raw)?)
                }
                _ => bail!(UNKNOWN),
            };
            CliAction::Engine(sub_act)
        }
        "rules" => CliAction::Rules(parse_rules(&mut iter, &mut data_dir)?),
        "proxies" => CliAction::Proxies(parse_proxies(&mut iter, &mut data_dir)?),
        "ports" => CliAction::Ports(parse_ports(&mut iter, &mut data_dir)?),
        "profiles" => {
            let op = next_value_skip_dir(&mut iter, &mut data_dir)?;
            let sub_act = match op.as_str() {
                "list" => {
                    expect_end(&mut iter, &mut data_dir)?;
                    ProfilesAction::List
                }
                "switch" => {
                    let id = next_value_skip_dir(&mut iter, &mut data_dir)?;
                    expect_end(&mut iter, &mut data_dir)?;
                    ProfilesAction::Switch(id)
                }
                "create" => {
                    let name = next_value_skip_dir(&mut iter, &mut data_dir)?;
                    expect_end(&mut iter, &mut data_dir)?;
                    ProfilesAction::Create(name)
                }
                "delete" => {
                    let id = next_value_skip_dir(&mut iter, &mut data_dir)?;
                    expect_end(&mut iter, &mut data_dir)?;
                    ProfilesAction::Delete(id)
                }
                _ => bail!(UNKNOWN),
            };
            CliAction::Profiles(sub_act)
        }
        "wifi" => {
            let op = next_value_skip_dir(&mut iter, &mut data_dir)?;
            let sub_act = match op.as_str() {
                "status" => {
                    expect_end(&mut iter, &mut data_dir)?;
                    WifiAction::Status
                }
                "connect" => {
                    let adapter_id = next_value_skip_dir(&mut iter, &mut data_dir)?;
                    let network_id = next_value_skip_dir(&mut iter, &mut data_dir)?;
                    expect_end(&mut iter, &mut data_dir)?;
                    WifiAction::Connect {
                        adapter_id,
                        network_id,
                    }
                }
                "disconnect" => {
                    let adapter_id = next_value_skip_dir(&mut iter, &mut data_dir)?;
                    expect_end(&mut iter, &mut data_dir)?;
                    WifiAction::Disconnect { adapter_id }
                }
                _ => bail!(UNKNOWN),
            };
            CliAction::Wifi(sub_act)
        }
        "tools" => CliAction::Tools(parse_tools(&mut iter, &mut data_dir)?),
        "web" => {
            let mut words = Vec::new();
            while let Some(arg) = iter.next() {
                let is_dir = match arg.to_str() {
                    Some(text) => take_global_data_dir(text, &mut iter, &mut data_dir)?,
                    None => false,
                };
                if !is_dir {
                    words.push(arg);
                }
            }
            CliAction::Web(crate::web::cli::parse(words).ok_or(UNKNOWN)?)
        }
        "scripts" => CliAction::Scripts(parse_scripts(&mut iter, &mut data_dir)?),
        "config" => {
            let op = next_value_skip_dir(&mut iter, &mut data_dir)?;
            let sub_act = match op.as_str() {
                "show" => {
                    expect_end(&mut iter, &mut data_dir)?;
                    ConfigAction::Show
                }
                "validate" => {
                    expect_end(&mut iter, &mut data_dir)?;
                    ConfigAction::Validate
                }
                "export" => {
                    let path = next_path_skip_dir(&mut iter, &mut data_dir)?;
                    expect_end(&mut iter, &mut data_dir)?;
                    ConfigAction::Export(path)
                }
                "import" => {
                    let path = next_path_skip_dir(&mut iter, &mut data_dir)?;
                    expect_end(&mut iter, &mut data_dir)?;
                    ConfigAction::Import(path)
                }
                _ => bail!(UNKNOWN),
            };
            CliAction::Config(sub_act)
        }
        "encryption" => {
            let op = next_value_skip_dir(&mut iter, &mut data_dir)?;
            ensure!(op == "status", UNKNOWN);
            expect_end(&mut iter, &mut data_dir)?;
            CliAction::EncryptionStatus
        }
        "autostart" => {
            let mut words = Vec::new();
            while let Some(arg) = iter.next() {
                let text = arg.to_str().ok_or(UNKNOWN)?;
                if !take_global_data_dir(text, &mut iter, &mut data_dir)? {
                    words.push(text.to_owned());
                }
            }
            CliAction::Autostart(match words.join(" ").as_str() {
                "" | "status" => AutostartAction::Status,
                "on" => AutostartAction::On,
                "off" => AutostartAction::Off,
                _ => bail!(UNKNOWN),
            })
        }
        "rule-data" => {
            let mut words = Vec::new();
            let mut proxy = String::new();
            while let Some(arg) = iter.next() {
                let text = arg.to_str().ok_or(UNKNOWN)?;
                if take_global_data_dir(text, &mut iter, &mut data_dir)? {
                    continue;
                }
                if text == "--proxy" {
                    proxy = next_str(&mut iter)?;
                } else {
                    words.push(text.to_owned());
                }
            }
            CliAction::RuleData(match words.join(" ").as_str() {
                "" | "status" if proxy.is_empty() => RuleDataAction::Status,
                "update" => RuleDataAction::Update { proxy },
                _ => bail!(UNKNOWN),
            })
        }
        "prompt" => {
            let mut lang = None;
            while let Some(arg) = iter.next() {
                let s = arg.to_str().ok_or(UNKNOWN)?;
                if take_global_data_dir(s, &mut iter, &mut data_dir)? {
                    continue;
                }
                match s {
                    "--lang" => {
                        let tag = next_str(&mut iter)?;
                        ensure!(Locale::from_tag(&tag).is_some(), UNKNOWN);
                        lang = Some(tag);
                    }
                    _ => bail!(UNKNOWN),
                }
            }
            CliAction::Prompt { lang }
        }
        _ => bail!(UNKNOWN),
    };
    let data_dir_given = data_dir.is_some();
    let data_dir = data_dir.unwrap_or_else(super::cli::existing_data_dir);
    Ok(CliCommand {
        data_dir,
        data_dir_given,
        action,
    })
}

fn parse_rules(
    iter: &mut std::vec::IntoIter<OsString>,
    data_dir: &mut Option<PathBuf>,
) -> Result<RulesAction> {
    let op = next_value_skip_dir(iter, data_dir)?;
    match op.as_str() {
        "list" => {
            expect_end(iter, data_dir)?;
            Ok(RulesAction::List)
        }
        "enable" => {
            let id = next_value_skip_dir(iter, data_dir)?;
            expect_end(iter, data_dir)?;
            Ok(RulesAction::Enable(id))
        }
        "disable" => {
            let id = next_value_skip_dir(iter, data_dir)?;
            expect_end(iter, data_dir)?;
            Ok(RulesAction::Disable(id))
        }
        "remove" => {
            let id = next_value_skip_dir(iter, data_dir)?;
            expect_end(iter, data_dir)?;
            Ok(RulesAction::Remove(id))
        }
        "add" => {
            let mut name = None;
            let mut domains = Vec::new();
            let mut processes = Vec::new();
            let mut cidrs = Vec::new();
            let mut ports = Vec::new();
            let mut protocol = TransportProtocol::Any;
            let mut action = None;
            let mut priority = 0i32;
            let mut via_nic = None;
            let mut enabled = true;
            let mut group = None;
            let mut tags = Vec::new();
            let mut match_any_host = false;
            while let Some(arg) = iter.next() {
                let s = arg.to_str().ok_or(UNKNOWN)?;
                if take_global_data_dir(s, iter, data_dir)? {
                    continue;
                }
                match s {
                    "--name" => name = Some(next_str(iter)?),
                    "--domain" => domains.push(next_str(iter)?),
                    "--process" => processes.push(next_str(iter)?),
                    "--cidr" => cidrs.push(next_str(iter)?),
                    "--port" => ports.push(next_str(iter)?),
                    "--protocol" => protocol = parse_transport(&next_str(iter)?)?,
                    "--action" => action = Some(parse_rule_action(&next_str(iter)?)?),
                    "--priority" => {
                        priority = next_str(iter)?
                            .parse::<i32>()
                            .map_err(|_| anyhow!(UNKNOWN))?;
                    }
                    "--via-nic" => via_nic = Some(next_str(iter)?),
                    "--disabled" => enabled = false,
                    "--group" => group = Some(next_str(iter)?),
                    "--tag" => tags.push(next_str(iter)?),
                    "--match-any-host" => match_any_host = true,
                    _ => bail!(UNKNOWN),
                }
            }
            let action = action.ok_or(UNKNOWN)?;
            Ok(RulesAction::Add(RuleAddArgs {
                name,
                domains,
                processes,
                cidrs,
                ports,
                protocol,
                action,
                priority,
                via_nic,
                enabled,
                group,
                tags,
                match_any_host,
            }))
        }
        "test" => {
            let mut domain = None;
            let mut ip = None;
            let mut port = 443u16;
            let mut protocol = TransportProtocol::Tcp;
            let mut process = String::new();
            let mut path = None;
            while let Some(arg) = iter.next() {
                let s = arg.to_str().ok_or(UNKNOWN)?;
                if take_global_data_dir(s, iter, data_dir)? {
                    continue;
                }
                match s {
                    "--domain" => domain = Some(next_str(iter)?),
                    "--ip" => {
                        ip = Some(
                            next_str(iter)?
                                .parse::<IpAddr>()
                                .map_err(|_| anyhow!(UNKNOWN))?,
                        );
                    }
                    "--port" => {
                        port = next_str(iter)?
                            .parse::<u16>()
                            .map_err(|_| anyhow!(UNKNOWN))?;
                        ensure!(port > 0, UNKNOWN);
                    }
                    "--protocol" => protocol = parse_transport(&next_str(iter)?)?,
                    "--process" => process = next_str(iter)?,
                    "--path" => path = Some(next_str(iter)?),
                    _ => bail!(UNKNOWN),
                }
            }
            let path = path.unwrap_or_else(|| process.clone());
            Ok(RulesAction::Test(RuleTestArgs {
                domain,
                ip,
                port,
                protocol,
                process,
                path,
            }))
        }
        _ => bail!(UNKNOWN),
    }
}

fn parse_proxies(
    iter: &mut std::vec::IntoIter<OsString>,
    data_dir: &mut Option<PathBuf>,
) -> Result<ProxiesAction> {
    let op = next_value_skip_dir(iter, data_dir)?;
    match op.as_str() {
        "list" => {
            expect_end(iter, data_dir)?;
            Ok(ProxiesAction::List)
        }
        "remove" => {
            let id = next_value_skip_dir(iter, data_dir)?;
            expect_end(iter, data_dir)?;
            Ok(ProxiesAction::Remove(id))
        }
        "test" => {
            let id = next_value_skip_dir(iter, data_dir)?;
            expect_end(iter, data_dir)?;
            Ok(ProxiesAction::Test(id))
        }
        "add" => {
            let mut name = None;
            let mut protocol = None;
            let mut host = None;
            let mut port = None;
            let mut username = None;
            let mut password_env = None;
            let mut password_file = None;
            let mut psk_env = None;
            let mut psk_file = None;
            let mut cipher = None;
            let mut tls_skip_verify = false;
            let mut tls_fragment = false;
            let mut supports_udp = None;
            let mut bind_nic_id = None;
            let mut tags = Vec::new();
            while let Some(arg) = iter.next() {
                let s = arg.to_str().ok_or(UNKNOWN)?;
                if take_global_data_dir(s, iter, data_dir)? {
                    continue;
                }
                match s {
                    "--name" => name = Some(next_str(iter)?),
                    "--protocol" => protocol = Some(parse_proxy_protocol(&next_str(iter)?)?),
                    "--host" => host = Some(next_str(iter)?),
                    "--port" => {
                        let p = next_str(iter)?
                            .parse::<u16>()
                            .map_err(|_| anyhow!(UNKNOWN))?;
                        ensure!(p > 0, UNKNOWN);
                        port = Some(p);
                    }
                    "--username" => username = Some(next_str(iter)?),
                    "--password-env" => password_env = Some(next_str(iter)?),
                    "--password-file" => password_file = Some(PathBuf::from(next_os(iter)?)),
                    "--ipsec-psk-env" => psk_env = Some(next_str(iter)?),
                    "--ipsec-psk-file" => psk_file = Some(PathBuf::from(next_os(iter)?)),
                    "--cipher" => {
                        let raw = next_str(iter)?;
                        cipher = Some(ShadowsocksCipher::from_name(&raw).ok_or(UNKNOWN)?);
                    }
                    "--tls-skip-verify" => tls_skip_verify = true,
                    "--tls-fragment" => tls_fragment = true,
                    "--udp" => supports_udp = Some(true),
                    "--no-udp" => supports_udp = Some(false),
                    "--bind-nic" => bind_nic_id = Some(next_str(iter)?),
                    "--tag" => tags.push(next_str(iter)?),
                    _ => bail!(UNKNOWN),
                }
            }
            ensure!(
                !(password_env.is_some() && password_file.is_some()),
                UNKNOWN
            );
            ensure!(!(psk_env.is_some() && psk_file.is_some()), UNKNOWN);
            Ok(ProxiesAction::Add(Box::new(ProxyAddArgs {
                name: name.ok_or(UNKNOWN)?,
                protocol: protocol.ok_or(UNKNOWN)?,
                host: host.ok_or(UNKNOWN)?,
                port: port.ok_or(UNKNOWN)?,
                username,
                password_env,
                password_file,
                psk_env,
                psk_file,
                cipher,
                tls_skip_verify,
                tls_fragment,
                supports_udp,
                bind_nic_id,
                tags,
            })))
        }
        _ => bail!(UNKNOWN),
    }
}

fn parse_ports(
    iter: &mut std::vec::IntoIter<OsString>,
    data_dir: &mut Option<PathBuf>,
) -> Result<PortsAction> {
    let op = next_value_skip_dir(iter, data_dir)?;
    match op.as_str() {
        "list" => {
            expect_end(iter, data_dir)?;
            Ok(PortsAction::List)
        }
        "enable" => {
            let id = next_value_skip_dir(iter, data_dir)?;
            expect_end(iter, data_dir)?;
            Ok(PortsAction::Enable(id))
        }
        "disable" => {
            let id = next_value_skip_dir(iter, data_dir)?;
            expect_end(iter, data_dir)?;
            Ok(PortsAction::Disable(id))
        }
        "remove" => {
            let id = next_value_skip_dir(iter, data_dir)?;
            expect_end(iter, data_dir)?;
            Ok(PortsAction::Remove(id))
        }
        "add" => {
            let mut name = None;
            let mut listen_addr = None;
            let mut protocol = PortProtocol::Mixed;
            let mut proxy_id = None;
            let mut follow_rules = None;
            let mut listen_nic_id = None;
            let mut outbound_nic_id = None;
            let mut allowed_clients = Vec::new();
            let mut enabled = true;
            while let Some(arg) = iter.next() {
                let s = arg.to_str().ok_or(UNKNOWN)?;
                if take_global_data_dir(s, iter, data_dir)? {
                    continue;
                }
                match s {
                    "--name" => name = Some(next_str(iter)?),
                    "--listen" => listen_addr = Some(next_str(iter)?),
                    "--protocol" => protocol = parse_port_protocol(&next_str(iter)?)?,
                    "--proxy" => proxy_id = Some(next_str(iter)?),
                    "--follow-rules" => follow_rules = Some(true),
                    "--no-follow-rules" => follow_rules = Some(false),
                    "--listen-nic" => listen_nic_id = Some(next_str(iter)?),
                    "--outbound-nic" => outbound_nic_id = Some(next_str(iter)?),
                    "--allow-client" => allowed_clients.push(next_str(iter)?),
                    "--disabled" => enabled = false,
                    _ => bail!(UNKNOWN),
                }
            }
            Ok(PortsAction::Add(PortAddArgs {
                name: name.ok_or(UNKNOWN)?,
                listen_addr: listen_addr.ok_or(UNKNOWN)?,
                protocol,
                proxy_id,
                follow_rules,
                listen_nic_id,
                outbound_nic_id,
                allowed_clients,
                enabled,
            }))
        }
        _ => bail!(UNKNOWN),
    }
}

fn parse_tools(
    iter: &mut std::vec::IntoIter<OsString>,
    data_dir: &mut Option<PathBuf>,
) -> Result<ToolsAction> {
    let op = next_value_skip_dir(iter, data_dir)?;
    match op.as_str() {
        "ports" => {
            let mut filter = None;
            let mut limit = 100usize;
            while let Some(arg) = iter.next() {
                let s = arg.to_str().ok_or(UNKNOWN)?;
                if take_global_data_dir(s, iter, data_dir)? {
                    continue;
                }
                match s {
                    "--filter" => filter = Some(next_str(iter)?),
                    "--limit" => limit = parse_limit(&next_str(iter)?, 500)?,
                    _ => bail!(UNKNOWN),
                }
            }
            Ok(ToolsAction::Ports { filter, limit })
        }
        "dns" => {
            let host = next_value_skip_dir(iter, data_dir)?;
            ensure!(!host.trim().is_empty(), UNKNOWN);
            expect_end(iter, data_dir)?;
            Ok(ToolsAction::Dns { host })
        }
        "ping" => {
            let mut target = None;
            while let Some(arg) = iter.next() {
                let s = arg.to_str().ok_or(UNKNOWN)?;
                if take_global_data_dir(s, iter, data_dir)? {
                    continue;
                }
                if target.is_some() {
                    bail!(UNKNOWN);
                }
                target = Some(s.to_owned());
            }
            Ok(ToolsAction::Ping {
                target: target.unwrap_or_else(|| DEFAULT_PING_TARGET.to_owned()),
            })
        }
        _ => bail!(UNKNOWN),
    }
}

fn parse_scripts(
    iter: &mut std::vec::IntoIter<OsString>,
    data_dir: &mut Option<PathBuf>,
) -> Result<ScriptsAction> {
    use crate::core::startup_scripts::{
        ScriptShell, DEFAULT_TIMEOUT_SECS, MAX_DELAY_SECS, MAX_TIMEOUT_SECS, MIN_TIMEOUT_SECS,
    };
    let op = next_value_skip_dir(iter, data_dir)?;
    match op.as_str() {
        "status" => {
            expect_end(iter, data_dir)?;
            Ok(ScriptsAction::Status)
        }
        "list" => {
            expect_end(iter, data_dir)?;
            Ok(ScriptsAction::List)
        }
        "enable" | "disable" => {
            let mut id = None;
            while let Some(arg) = iter.next() {
                let s = arg.to_str().ok_or(UNKNOWN)?;
                if take_global_data_dir(s, iter, data_dir)? {
                    continue;
                }
                if id.is_some() {
                    bail!(UNKNOWN);
                }
                id = Some(s.to_owned());
            }
            if op == "enable" {
                Ok(ScriptsAction::Enable(id))
            } else {
                Ok(ScriptsAction::Disable(id))
            }
        }
        "remove" => {
            let id = next_value_skip_dir(iter, data_dir)?;
            expect_end(iter, data_dir)?;
            Ok(ScriptsAction::Remove(id))
        }
        "run" => {
            let id = next_value_skip_dir(iter, data_dir)?;
            expect_end(iter, data_dir)?;
            Ok(ScriptsAction::Run(id))
        }
        "add" => {
            let mut name = None;
            let mut shell = ScriptShell::Auto;
            let mut content = None;
            let mut file = None;
            let mut working_dir = None;
            let mut delay_secs = 0u16;
            let mut timeout_secs = DEFAULT_TIMEOUT_SECS;
            let mut enabled = true;
            while let Some(arg) = iter.next() {
                let s = arg.to_str().ok_or(UNKNOWN)?;
                if take_global_data_dir(s, iter, data_dir)? {
                    continue;
                }
                match s {
                    "--name" => name = Some(next_str(iter)?),
                    "--shell" => {
                        shell = ScriptShell::parse(&next_str(iter)?).ok_or(UNKNOWN)?;
                    }
                    "--content" => content = Some(next_str(iter)?),
                    "--file" => file = Some(PathBuf::from(next_os(iter)?)),
                    "--working-dir" => working_dir = Some(next_str(iter)?),
                    "--delay" => {
                        let d = next_str(iter)?
                            .parse::<u16>()
                            .map_err(|_| anyhow!(UNKNOWN))?;
                        ensure!(d <= MAX_DELAY_SECS, UNKNOWN);
                        delay_secs = d;
                    }
                    "--timeout" => {
                        let t = next_str(iter)?
                            .parse::<u16>()
                            .map_err(|_| anyhow!(UNKNOWN))?;
                        ensure!((MIN_TIMEOUT_SECS..=MAX_TIMEOUT_SECS).contains(&t), UNKNOWN);
                        timeout_secs = t;
                    }
                    "--disabled" => enabled = false,
                    _ => bail!(UNKNOWN),
                }
            }
            ensure!(content.is_some() != file.is_some(), UNKNOWN);
            Ok(ScriptsAction::Add(ScriptAddArgs {
                name: name.ok_or(UNKNOWN)?,
                shell,
                content,
                file,
                working_dir,
                delay_secs,
                timeout_secs,
                enabled,
            }))
        }
        _ => bail!(UNKNOWN),
    }
}

/// Live executable path for CLI examples and the Settings Agent prompt.
pub(crate) fn current_exe_display() -> String {
    std::env::current_exe()
        .ok()
        .map(|p| p.to_string_lossy().into_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| {
            if cfg!(windows) {
                "proxyfilter.exe".to_owned()
            } else {
                "proxyfilter".to_owned()
            }
        })
}

#[cfg_attr(not(feature = "console"), allow(unused_imports))]
pub(crate) use super::shared::agent_prompt_for;

/// Execute a parsed CLI subcommand and emit one compact JSON line to stdout.
pub(crate) fn execute(cmd: CliCommand) -> Result<()> {
    let out = match cmd.action {
        CliAction::Status => cmd_status(&cmd.data_dir)?,
        CliAction::Engine(a) => cmd_engine(&cmd.data_dir, a)?,
        CliAction::Rules(a) => cmd_rules(&cmd.data_dir, a)?,
        CliAction::Proxies(a) => cmd_proxies(&cmd.data_dir, a)?,
        CliAction::Ports(a) => cmd_ports(&cmd.data_dir, a)?,
        CliAction::Profiles(a) => cmd_profiles(&cmd.data_dir, a)?,
        CliAction::Connections { limit } => cmd_connections(&cmd.data_dir, limit)?,
        CliAction::Logs { limit } => cmd_logs(&cmd.data_dir, limit)?,
        CliAction::Hits => cmd_hits(&cmd.data_dir)?,
        CliAction::Wifi(a) => cmd_wifi(a)?,
        CliAction::Tools(a) => cmd_tools(a)?,
        CliAction::Scripts(a) => cmd_scripts(&cmd.data_dir, a)?,
        CliAction::Config(a) => cmd_config(&cmd.data_dir, a)?,
        CliAction::Web(a) => crate::web::cli::execute(&cmd.data_dir, a)?,
        CliAction::EncryptionStatus => cmd_encryption_status(&cmd.data_dir)?,
        CliAction::Autostart(a) => cmd_autostart(&cmd.data_dir, a)?,
        CliAction::RuleData(a) => cmd_rule_data(&cmd.data_dir, a)?,
        CliAction::Prompt { lang } => {
            let locale = lang
                .as_deref()
                .and_then(Locale::from_tag)
                .unwrap_or_else(i18n::current);
            let exe = current_exe_display();
            json!({
                "ok": true,
                "lang": locale.tag(),
                "prompt": agent_prompt_for(locale, &exe),
            })
        }
    };
    println!("{out}");
    Ok(())
}

#[cfg(feature = "console")]
fn cmd_rule_data(data_dir: &Path, action: RuleDataAction) -> Result<Value> {
    use crate::core::rule_data::{save_geo, save_list};
    use proxyfilter_core::rulesets;

    let (_, cfg, _) = load_config(data_dir)?;
    let seconds = |path: PathBuf| {
        let modified = std::fs::metadata(path).ok()?.modified().ok()?;
        Some(modified.duration_since(UNIX_EPOCH).ok()?.as_secs())
    };
    let dir = data_dir.join(rulesets::DIRECTORY);
    let mut failed = Vec::new();
    let mut reloaded = false;
    if let RuleDataAction::Update { proxy } = action {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        runtime.block_on(async {
            if let Err(fault) = save_geo(data_dir, &proxy).await {
                failed.push(json!({ "item": "geo", "reason": format!("{fault:?}") }));
            }
            for list in &cfg.rule_lists {
                if let Err(fault) = save_list(data_dir, &list.url, &proxy).await {
                    failed.push(json!({ "item": list.name, "reason": format!("{fault:?}") }));
                }
            }
        });
        // A running instance reads the new files when it reloads.
        reloaded = try_ipc_reload(data_dir).0;
    }
    let lists: Vec<Value> = cfg
        .rule_lists
        .iter()
        .map(|list| {
            json!({
                "name": list.name,
                "url": list.url,
                "downloaded": seconds(dir.join(rulesets::list_file(&list.url))),
            })
        })
        .collect();
    let has_failures = !failed.is_empty();
    let out = json!({
        "ok": !has_failures,
        "geosite": seconds(dir.join(rulesets::GEOSITE_FILE)),
        "geoip": seconds(dir.join(rulesets::GEOIP_FILE)),
        "lists": lists,
        "failed": failed,
        "reloaded": reloaded,
    });
    if has_failures {
        println!("{out}");
        return Err(JsonExit(1).into());
    }
    Ok(out)
}

#[cfg(not(feature = "console"))]
fn cmd_rule_data(_: &Path, _: RuleDataAction) -> Result<Value> {
    bail!(UNKNOWN)
}

fn open_store(data_dir: &Path) -> Result<(PersistenceStore, bool)> {
    let store = PersistenceStore::new(data_dir);
    let encrypted = store.is_encrypted()?;
    if encrypted {
        let pw = crate::core::passphrase::resolve_cli_passphrase(false)?;
        store.unlock(pw.as_str())?;
    }
    Ok((store, encrypted))
}

fn open_store_non_interactive(data_dir: &Path) -> Result<(PersistenceStore, bool, bool)> {
    let store = PersistenceStore::new(data_dir);
    let encrypted = store.is_encrypted().unwrap_or(false);
    if !encrypted {
        return Ok((store, false, false));
    }
    if let Some(path) = crate::core::passphrase::env_passphrase_file() {
        let pw = crate::core::passphrase::read_passphrase_file(Path::new(&path))?;
        store.unlock(pw.as_str())?;
        return Ok((store, true, false));
    }
    Ok((store, true, true))
}

fn load_config(data_dir: &Path) -> Result<(PersistenceStore, proxyfilter_core::AppConfig, bool)> {
    let (store, encrypted) = open_store(data_dir)?;
    let cfg = store
        .load_or_default()
        .map_err(|e| super::notices::classify(e, super::notices::CONFIG_READ))?;
    Ok((store, cfg, encrypted))
}

fn save_config_checked(store: &PersistenceStore, cfg: &proxyfilter_core::AppConfig) -> Result<()> {
    store
        .save_config(cfg)
        .map_err(|e| super::notices::classify(e, super::notices::SAVE))
}

fn sync_active_profile_offline(
    data_dir: &Path,
    store: &PersistenceStore,
    cfg: &proxyfilter_core::AppConfig,
) {
    if let Some(active) = cfg.active_profile.as_deref() {
        let lib = ProfileLibrary::with_session_key(data_dir, store.session_key());
        let name = lib
            .list()
            .ok()
            .and_then(|items| items.into_iter().find(|p| p.id == active).map(|p| p.name))
            .unwrap_or_else(|| active.to_owned());
        let _ = lib.sync(active, &cfg.routing_profile(&name));
    }
}

fn try_ipc_reload(data_dir: &Path) -> (bool, Option<String>) {
    match ipc::send(data_dir, &Request::ReloadConfig, Duration::from_secs(10)) {
        Ok(Reply::Ack) => (true, None),
        Ok(_) => (false, Some(codes::PROTOCOL.to_owned())),
        Err(Failure::Transport(proxyfilter_engine::ipc::ClientError::Unreachable)) => (false, None),
        Err(other) => (false, Some(other.code())),
    }
}

fn ipc_failure_to_err(f: Failure) -> anyhow::Error {
    let problem = f.problem();
    if let Failure::Remote { ref code, .. } = f {
        if is_valid_pf_code(code) {
            return anyhow::Error::new(RemoteIpcError {
                code: code.clone(),
                problem,
            })
            .context(problem);
        }
    }
    anyhow::Error::new(problem)
}

fn unique_id(prefix: &str, existing: impl Fn(&str) -> bool) -> String {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    loop {
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        let candidate = format!("{prefix}-{nanos}-{n}");
        if !existing(&candidate) {
            return candidate;
        }
    }
}

fn resolve_index<'a>(
    query: &str,
    items: impl Iterator<Item = (&'a str, &'a str)>,
) -> Result<usize> {
    let list: Vec<_> = items.collect();
    if let Some(pos) = list.iter().position(|(id, _)| *id == query) {
        return Ok(pos);
    }
    let matches: Vec<_> = list
        .iter()
        .enumerate()
        .filter(|(_, (_, name))| name.eq_ignore_ascii_case(query))
        .map(|(i, _)| i)
        .collect();
    match matches.as_slice() {
        [idx] => Ok(*idx),
        [] => Err(anyhow!("no matching entry found").context(UNKNOWN)),
        _ => Err(anyhow!("ambiguous name; specify the id instead").context(UNKNOWN)),
    }
}

/// A secret named by an environment variable or a file, never typed as an
/// argument.
fn secret_argument(
    variable: Option<String>,
    file: Option<PathBuf>,
) -> Result<Option<Zeroizing<String>>> {
    let Some(variable) = variable else {
        return file.map(|path| read_secret_file(&path)).transpose();
    };
    let value = Zeroizing::new(
        std::env::var(&variable)
            .map_err(|_| anyhow::Error::new(proxyfilter_core::issue::Issue::Credentials))?,
    );
    ensure!(
        !value.is_empty() && value.len() <= MAX_CREDENTIAL_BYTES,
        proxyfilter_core::issue::Issue::Credentials
    );
    Ok(Some(value))
}

fn redact_proxy(p: &ProxyNode) -> Value {
    json!({
        "id": p.id,
        "name": p.name,
        "protocol": p.protocol,
        "host": p.host,
        "port": p.port,
        "has_auth": p.has_credentials(),
        "has_ipsec_psk": p.ipsec_psk.is_some(),
        "cipher": p.cipher,
        "tls_skip_verify": p.tls_skip_verify,
        "tls_fragment": p.tls_fragment,
        "supports_udp": p.supports_udp,
        "bind_nic_id": p.bind_nic_id,
        "dns": p.dns,
        "tags": p.tags,
    })
}

fn redact_port(p: &ProxyPort) -> Value {
    json!({
        "id": p.id,
        "name": p.name,
        "enabled": p.enabled,
        "listen_addr": p.listen_addr,
        "listen_nic_id": p.listen_nic_id,
        "more_listen": p.more_listen,
        "allowed_clients": p.allowed_clients,
        "follow_rules": p.follow_rules,
        "proxy_id": p.proxy_id,
        "outbound_nic_id": p.outbound_nic_id,
        "protocol": p.protocol,
        "has_auth": p.auth.is_some(),
    })
}

fn redact_config(cfg: &proxyfilter_core::AppConfig) -> Value {
    let mut value = serde_json::to_value(cfg).unwrap_or_else(|_| json!({}));
    if let Some(obj) = value.as_object_mut() {
        let has_mixed_auth = cfg.mixed_auth.is_some();
        obj.remove("mixed_auth");
        obj.insert("has_mixed_auth".to_owned(), json!(has_mixed_auth));
        obj.insert(
            "proxies".to_owned(),
            Value::Array(cfg.proxies.iter().map(redact_proxy).collect()),
        );
        obj.insert(
            "proxy_ports".to_owned(),
            Value::Array(cfg.proxy_ports.iter().map(redact_port).collect()),
        );
    }
    value
}

fn cmd_status(data_dir: &Path) -> Result<Value> {
    let live = ipc::status(data_dir, Duration::from_millis(500)).ok();
    let (store, encrypted, locked) = open_store_non_interactive(data_dir)?;
    let disk_cfg = if locked {
        None
    } else {
        store.load_or_default().ok()
    };
    let listen_addr = disk_cfg.as_ref().map(|c| c.mixed_listen_addr.clone());
    let rules_count = disk_cfg.as_ref().map(|c| c.rules.len());
    let proxies_count = disk_cfg.as_ref().map(|c| c.proxies.len());
    let ports_count = disk_cfg.as_ref().map(|c| c.proxy_ports.len());
    let data_dir_str = data_dir.to_string_lossy().into_owned();
    if let Some(report) = live {
        Ok(json!({
            "ok": true,
            "running": true,
            "source": "ipc",
            "version": report.app_version,
            "data_dir": data_dir_str,
            "encrypted": encrypted,
            "locked": locked,
            "engine": report.engine,
            "listener": report.listener,
            "run_mode": report.run_mode,
            "listen_addr": listen_addr,
            "active_profile": report.active_profile,
            "rules_count": rules_count,
            "proxies_count": proxies_count,
            "ports_count": ports_count,
            "uptime_secs": report.uptime_secs,
            "config_revision": report.config_revision,
            "active_connections": report.active_connections,
            "total_connections": report.total_connections,
            "blocked_connections": report.blocked_connections,
            "error_connections": report.error_connections,
            "total_up_bytes": report.total_up_bytes,
            "total_down_bytes": report.total_down_bytes,
            "daemon_rss_kb": report.daemon_rss_kb,
            "busy": report.busy,
            "last_error": report.last_error,
        }))
    } else {
        Ok(json!({
            "ok": true,
            "running": false,
            "source": "disk",
            "version": crate::VERSION,
            "data_dir": data_dir_str,
            "encrypted": encrypted,
            "locked": locked,
            "engine": disk_cfg.as_ref().map(|c| c.active_engine),
            "listen_addr": listen_addr,
            "active_profile": disk_cfg.as_ref().and_then(|c| c.active_profile.clone()),
            "rules_count": rules_count,
            "proxies_count": proxies_count,
            "ports_count": ports_count,
        }))
    }
}

fn cmd_engine(data_dir: &Path, action: EngineAction) -> Result<Value> {
    match action {
        EngineAction::Start => {
            ipc::send(data_dir, &Request::StartListener, ipc::CONTROL_TIMEOUT)
                .map_err(ipc_failure_to_err)?;
            Ok(json!({ "ok": true, "action": "start" }))
        }
        EngineAction::Stop => {
            ipc::send(data_dir, &Request::StopListener, ipc::CONTROL_TIMEOUT)
                .map_err(ipc_failure_to_err)?;
            Ok(json!({ "ok": true, "action": "stop" }))
        }
        EngineAction::Restart => {
            ipc::send(data_dir, &Request::RestartListener, ipc::CONTROL_TIMEOUT)
                .map_err(ipc_failure_to_err)?;
            Ok(json!({ "ok": true, "action": "restart" }))
        }
        EngineAction::Reload => {
            ipc::send(data_dir, &Request::ReloadConfig, ipc::CONTROL_TIMEOUT)
                .map_err(ipc_failure_to_err)?;
            Ok(json!({ "ok": true, "action": "reload" }))
        }
        EngineAction::List => {
            if let Ok(report) = ipc::status(data_dir, Duration::from_millis(500)) {
                return Ok(json!({
                    "ok": true,
                    "source": "ipc",
                    "active": report.engine,
                    "engines": report.engines,
                }));
            }
            let active = open_store_non_interactive(data_dir)
                .ok()
                .filter(|(_, _, locked)| !locked)
                .and_then(|(store, _, _)| store.load_or_default().ok())
                .map(|c| c.active_engine);
            let engines: Vec<_> = EngineRegistry::with_defaults()
                .descriptors()
                .into_iter()
                .map(|d| {
                    json!({
                        "mode": d.mode,
                        "name": d.name,
                        "runnable": d.stage.runnable(),
                        "stage": d.stage,
                    })
                })
                .collect();
            Ok(json!({
                "ok": true,
                "source": "local",
                "active": active,
                "engines": engines,
            }))
        }
        EngineAction::Mode(engine) => {
            match ipc::send(
                data_dir,
                &Request::SwitchEngine { engine },
                ipc::CONTROL_TIMEOUT,
            ) {
                Ok(Reply::Ack) => {
                    return Ok(json!({
                        "ok": true,
                        "source": "ipc",
                        "engine": engine,
                    }));
                }
                Err(Failure::Transport(proxyfilter_engine::ipc::ClientError::Unreachable)) => {}
                Err(other) => return Err(ipc_failure_to_err(other)),
                Ok(_) => return Err(anyhow!(Problem::new(tr::unknown_option, codes::PROTOCOL))),
            }
            let target = EngineRegistry::with_defaults()
                .try_create(engine)
                .context(super::notices::ENGINE_UNKNOWN)?;
            ensure!(target.stage().runnable(), super::notices::UNSUPPORTED);
            let (store, mut cfg, _) = load_config(data_dir)?;
            cfg.active_engine = engine;
            cfg.validate()?;
            save_config_checked(&store, &cfg)?;
            Ok(json!({
                "ok": true,
                "source": "disk",
                "engine": engine,
                "reloaded": false,
            }))
        }
    }
}

fn cmd_rules(data_dir: &Path, action: RulesAction) -> Result<Value> {
    let (store, mut cfg, _) = load_config(data_dir)?;
    match action {
        RulesAction::List => Ok(json!({
            "ok": true,
            "count": cfg.rules.len(),
            "default_action": cfg.default_action,
            "default_rule_enabled": cfg.default_rule_enabled,
            "rules": cfg.rules,
        })),
        RulesAction::Add(args) => {
            let id = unique_id("rule", |cand| cfg.rules.iter().any(|r| r.id == cand));
            let name = args.name.unwrap_or_else(|| {
                args.domains
                    .first()
                    .or_else(|| args.processes.first())
                    .or_else(|| args.cidrs.first())
                    .cloned()
                    .unwrap_or_else(|| id.clone())
            });
            let rule = RoutingRule {
                id,
                name,
                enabled: args.enabled,
                priority: args.priority,
                processes: args.processes,
                domains: args.domains,
                cidrs: args.cidrs,
                ports: args.ports,
                protocol: args.protocol,
                action: args.action,
                via_nic: args.via_nic,
                group: args.group,
                tags: args.tags,
                match_any_host: args.match_any_host,
                ..Default::default()
            };
            cfg.rules.push(rule.clone());
            cfg.validate()?;
            save_config_checked(&store, &cfg)?;
            let (reloaded, reload_error) = try_ipc_reload(data_dir);
            if !reloaded {
                sync_active_profile_offline(data_dir, &store, &cfg);
            }
            Ok(json!({
                "ok": true,
                "rule": rule,
                "reloaded": reloaded,
                "reload_error": reload_error,
            }))
        }
        RulesAction::Enable(q) => set_rule_enabled(data_dir, &store, &mut cfg, &q, true),
        RulesAction::Disable(q) => set_rule_enabled(data_dir, &store, &mut cfg, &q, false),
        RulesAction::Remove(q) => {
            let idx = resolve_index(
                &q,
                cfg.rules.iter().map(|r| (r.id.as_str(), r.name.as_str())),
            )?;
            let removed = cfg.rules.remove(idx);
            cfg.validate()?;
            save_config_checked(&store, &cfg)?;
            let (reloaded, reload_error) = try_ipc_reload(data_dir);
            if !reloaded {
                sync_active_profile_offline(data_dir, &store, &cfg);
            }
            Ok(json!({
                "ok": true,
                "removed_id": removed.id,
                "reloaded": reloaded,
                "reload_error": reload_error,
            }))
        }
        RulesAction::Test(args) => {
            let policy = DefaultRulePolicy {
                enabled: cfg.default_rule_enabled,
                priority: cfg.default_rule_priority,
            };
            let snapshot = CompiledRuleSnapshot::compile_with_chains(
                1,
                Tables {
                    rules: cfg.rules,
                    proxies: cfg.proxies,
                    groups: cfg.proxy_groups,
                    chains: cfg.proxy_chains,
                },
                cfg.default_action,
                policy,
            );
            let outcome = snapshot.preview(&FlowQuery {
                process_name: &args.process,
                process_path: &args.path,
                dst_domain: args.domain.as_deref(),
                dst_ip: args.ip,
                dst_port: args.port,
                protocol: args.protocol,
            });
            Ok(json!({
                "ok": true,
                "rule_id": outcome.rule_id,
                "rule_name": outcome.rule_name,
                "rule_source": outcome.rule_source,
                "action": outcome.action,
                "via_nic": outcome.via_nic,
                "nic_missing_policy": outcome.nic_missing_policy,
                "eval_ns": outcome.eval_ns,
            }))
        }
    }
}

fn read_secret_file(path: &Path) -> Result<Zeroizing<String>> {
    #[cfg(unix)]
    let file = {
        use std::os::unix::fs::OpenOptionsExt;
        std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path)
            .map_err(|e| anyhow::Error::new(e).context(super::notices::DATA_ACCESS))?
    };
    #[cfg(not(unix))]
    let file = {
        let meta = path
            .symlink_metadata()
            .map_err(|e| anyhow::Error::new(e).context(super::notices::DATA_ACCESS))?;
        ensure!(
            !meta.file_type().is_symlink() && meta.is_file(),
            super::notices::DATA_ACCESS
        );
        std::fs::File::open(path)
            .map_err(|e| anyhow::Error::new(e).context(super::notices::DATA_ACCESS))?
    };
    let meta = file
        .metadata()
        .map_err(|e| anyhow::Error::new(e).context(super::notices::DATA_ACCESS))?;
    ensure!(meta.is_file(), super::notices::DATA_ACCESS);
    let mut raw = Zeroizing::new(Vec::new());
    file.take((MAX_CREDENTIAL_BYTES + 3) as u64)
        .read_to_end(&mut raw)
        .map_err(|e| anyhow::Error::new(e).context(super::notices::DATA_ACCESS))?;
    let utf8 = std::str::from_utf8(&raw)
        .map_err(|e| anyhow::Error::new(e).context(proxyfilter_core::issue::Issue::Credentials))?;
    let mut text = Zeroizing::new(utf8.to_owned());
    drop(raw);
    if text.ends_with('\n') {
        text.pop();
        if text.ends_with('\r') {
            text.pop();
        }
    }
    ensure!(
        !text.is_empty() && text.len() <= MAX_CREDENTIAL_BYTES,
        proxyfilter_core::issue::Issue::Credentials
    );
    Ok(text)
}

fn cmd_proxies(data_dir: &Path, action: ProxiesAction) -> Result<Value> {
    let (store, mut cfg, _) = load_config(data_dir)?;
    match action {
        ProxiesAction::List => Ok(json!({
            "ok": true,
            "count": cfg.proxies.len(),
            "proxies": cfg.proxies.iter().map(redact_proxy).collect::<Vec<_>>(),
        })),
        ProxiesAction::Add(args) => {
            let password = secret_argument(args.password_env, args.password_file)?;
            let psk = secret_argument(args.psk_env, args.psk_file)?;
            let id = unique_id("proxy", |cand| cfg.proxies.iter().any(|p| p.id == cand));
            let supports_udp = args
                .supports_udp
                .unwrap_or_else(|| args.protocol.supports_udp());
            let node = ProxyNode {
                ipsec_psk: psk.as_deref().cloned(),
                id,
                name: args.name,
                protocol: args.protocol,
                host: args.host,
                port: args.port,
                username: args.username,
                password: password.as_deref().cloned(),
                cipher: args.cipher,
                tls_skip_verify: args.tls_skip_verify,
                tls_fragment: args.tls_fragment,
                supports_udp,
                bind_nic_id: args.bind_nic_id,
                dns: Vec::new(),
                tags: args.tags,
                latency_ms: None,
                healthy: false,
            };
            drop(password);
            let summary = redact_proxy(&node);
            cfg.proxies.push(node);
            cfg.validate()?;
            save_config_checked(&store, &cfg)?;
            let (reloaded, reload_error) = try_ipc_reload(data_dir);
            if !reloaded {
                sync_active_profile_offline(data_dir, &store, &cfg);
            }
            Ok(json!({
                "ok": true,
                "proxy": summary,
                "reloaded": reloaded,
                "reload_error": reload_error,
            }))
        }
        ProxiesAction::Remove(q) => {
            let idx = resolve_index(
                &q,
                cfg.proxies.iter().map(|p| (p.id.as_str(), p.name.as_str())),
            )?;
            let removed = cfg.proxies.remove(idx);
            cfg.validate()?;
            save_config_checked(&store, &cfg)?;
            let (reloaded, reload_error) = try_ipc_reload(data_dir);
            if !reloaded {
                sync_active_profile_offline(data_dir, &store, &cfg);
            }
            Ok(json!({
                "ok": true,
                "removed_id": removed.id,
                "reloaded": reloaded,
                "reload_error": reload_error,
            }))
        }
        ProxiesAction::Test(q) => {
            let idx = resolve_index(
                &q,
                cfg.proxies.iter().map(|p| (p.id.as_str(), p.name.as_str())),
            )?;
            let node = &cfg.proxies[idx];
            match tcp_probe(&node.host, node.port, TCP_TIMEOUT) {
                Ok((ip, ms)) => Ok(json!({
                    "ok": true,
                    "id": node.id,
                    "name": node.name,
                    "reachable": true,
                    "ip": ip.to_string(),
                    "latency_ms": ms,
                })),
                Err(kind) => Ok(json!({
                    "ok": true,
                    "id": node.id,
                    "name": node.name,
                    "reachable": false,
                    "latency_ms": Value::Null,
                    "error": kind,
                })),
            }
        }
    }
}

fn cmd_ports(data_dir: &Path, action: PortsAction) -> Result<Value> {
    let (store, mut cfg, _) = load_config(data_dir)?;
    match action {
        PortsAction::List => Ok(json!({
            "ok": true,
            "count": cfg.proxy_ports.len(),
            "ports": cfg.proxy_ports.iter().map(redact_port).collect::<Vec<_>>(),
        })),
        PortsAction::Add(args) => {
            let id = unique_id("port", |cand| cfg.proxy_ports.iter().any(|p| p.id == cand));
            let follow_rules = args.follow_rules.unwrap_or(args.proxy_id.is_none());
            let port = ProxyPort {
                id,
                name: args.name,
                enabled: args.enabled,
                listen_addr: args.listen_addr,
                listen_nic_id: args.listen_nic_id,
                more_listen: Vec::new(),
                allowed_clients: args.allowed_clients,
                follow_rules,
                proxy_id: args.proxy_id,
                outbound_nic_id: args.outbound_nic_id,
                auth: None,
                protocol: args.protocol,
            };
            let summary = redact_port(&port);
            cfg.proxy_ports.push(port);
            cfg.validate()?;
            save_config_checked(&store, &cfg)?;
            let (reloaded, reload_error) = try_ipc_reload(data_dir);
            Ok(json!({
                "ok": true,
                "port": summary,
                "reloaded": reloaded,
                "reload_error": reload_error,
            }))
        }
        PortsAction::Enable(q) => set_port_enabled(data_dir, &store, &mut cfg, &q, true),
        PortsAction::Disable(q) => set_port_enabled(data_dir, &store, &mut cfg, &q, false),
        PortsAction::Remove(q) => {
            let idx = resolve_index(
                &q,
                cfg.proxy_ports
                    .iter()
                    .map(|p| (p.id.as_str(), p.name.as_str())),
            )?;
            let removed = cfg.proxy_ports.remove(idx);
            cfg.validate()?;
            save_config_checked(&store, &cfg)?;
            let (reloaded, reload_error) = try_ipc_reload(data_dir);
            Ok(json!({
                "ok": true,
                "removed_id": removed.id,
                "reloaded": reloaded,
                "reload_error": reload_error,
            }))
        }
    }
}

fn set_rule_enabled(
    data_dir: &Path,
    store: &PersistenceStore,
    cfg: &mut proxyfilter_core::AppConfig,
    q: &str,
    enabled: bool,
) -> Result<Value> {
    let idx = resolve_index(
        q,
        cfg.rules.iter().map(|r| (r.id.as_str(), r.name.as_str())),
    )?;
    cfg.rules[idx].enabled = enabled;
    let rule = cfg.rules[idx].clone();
    cfg.validate()?;
    save_config_checked(store, cfg)?;
    let (reloaded, reload_error) = try_ipc_reload(data_dir);
    if !reloaded {
        sync_active_profile_offline(data_dir, store, cfg);
    }
    Ok(json!({
        "ok": true,
        "rule": rule,
        "reloaded": reloaded,
        "reload_error": reload_error,
    }))
}

fn set_port_enabled(
    data_dir: &Path,
    store: &PersistenceStore,
    cfg: &mut proxyfilter_core::AppConfig,
    q: &str,
    enabled: bool,
) -> Result<Value> {
    let idx = resolve_index(
        q,
        cfg.proxy_ports
            .iter()
            .map(|p| (p.id.as_str(), p.name.as_str())),
    )?;
    cfg.proxy_ports[idx].enabled = enabled;
    let summary = redact_port(&cfg.proxy_ports[idx]);
    cfg.validate()?;
    save_config_checked(store, cfg)?;
    let (reloaded, reload_error) = try_ipc_reload(data_dir);
    Ok(json!({
        "ok": true,
        "port": summary,
        "reloaded": reloaded,
        "reload_error": reload_error,
    }))
}

fn free_profile_name(name: &str, taken: &[String]) -> String {
    let same = |a: &str, b: &str| a.trim().to_lowercase() == b.trim().to_lowercase();
    if !taken.iter().any(|other| same(other, name)) {
        return name.to_owned();
    }
    let base = name.trim();
    (2..)
        .map(|n| {
            let suffix = format!(" ({n})");
            let room = MAX_PROFILE_NAME_CHARS.saturating_sub(suffix.chars().count());
            format!("{}{suffix}", base.chars().take(room).collect::<String>())
        })
        .find(|candidate| !taken.iter().any(|other| same(other, candidate)))
        .unwrap_or_else(|| name.to_owned())
}

fn cmd_profiles(data_dir: &Path, action: ProfilesAction) -> Result<Value> {
    match action {
        ProfilesAction::List => {
            if let Ok(Reply::Profiles { active, profiles }) =
                ipc::send(data_dir, &Request::ListProfiles, ipc::QUERY_TIMEOUT)
            {
                return Ok(json!({
                    "ok": true,
                    "source": "ipc",
                    "active": active,
                    "profiles": profiles,
                }));
            }
            let (store, cfg, _) = load_config(data_dir)?;
            let lib = ProfileLibrary::with_session_key(data_dir, store.session_key());
            let profiles: Vec<_> = lib
                .list()?
                .into_iter()
                .map(|p| {
                    json!({
                        "id": p.id,
                        "name": p.name,
                        "error": p.error,
                    })
                })
                .collect();
            Ok(json!({
                "ok": true,
                "source": "disk",
                "active": cfg.active_profile,
                "profiles": profiles,
            }))
        }
        ProfilesAction::Switch(q) => {
            match ipc::send(data_dir, &Request::ListProfiles, ipc::QUERY_TIMEOUT) {
                Ok(Reply::Profiles { profiles, .. }) => {
                    let idx = resolve_index(
                        &q,
                        profiles.iter().map(|p| (p.id.as_str(), p.name.as_str())),
                    )?;
                    let id = profiles[idx].id.clone();
                    let name = profiles[idx].name.clone();
                    ipc::send(
                        data_dir,
                        &Request::SwitchProfile { id: id.clone() },
                        ipc::CONTROL_TIMEOUT,
                    )
                    .map_err(ipc_failure_to_err)?;
                    return Ok(json!({
                        "ok": true,
                        "source": "ipc",
                        "active": id,
                        "name": name,
                    }));
                }
                Err(Failure::Transport(proxyfilter_engine::ipc::ClientError::Unreachable)) => {}
                Err(other) => return Err(ipc_failure_to_err(other)),
                Ok(_) => return Err(anyhow!(Problem::new(tr::unknown_option, codes::PROTOCOL))),
            }
            let (store, cfg, _) = load_config(data_dir)?;
            let lib = ProfileLibrary::with_session_key(data_dir, store.session_key());
            let list = lib
                .list()
                .map_err(|e| super::notices::classify(e, super::notices::DATA_ACCESS))?;
            let idx = resolve_index(&q, list.iter().map(|p| (p.id.as_str(), p.name.as_str())))?;
            let target = &list[idx];
            let profile = lib
                .load(&target.id)
                .map_err(|e| super::notices::classify(e, super::notices::CONFIG_INVALID))?;
            if let Some(current_id) = cfg.active_profile.as_deref() {
                if current_id != target.id {
                    if list.iter().any(|p| p.id == current_id) {
                        let name = list
                            .iter()
                            .find(|p| p.id == current_id)
                            .map(|p| p.name.clone())
                            .unwrap_or_else(|| current_id.to_owned());
                        lib.sync(current_id, &cfg.routing_profile(&name))
                            .map_err(|e| {
                                super::notices::classify(e, super::notices::PROFILE_SYNC)
                            })?;
                    } else if super::profiles::has_unarchived_routing(&cfg) {
                        super::profiles::create_backup(&lib, &cfg).map_err(|e| {
                            super::notices::classify(e, super::notices::PROFILE_BACKUP)
                        })?;
                    }
                }
            } else if super::profiles::has_unarchived_routing(&cfg) {
                super::profiles::create_backup(&lib, &cfg)
                    .map_err(|e| super::notices::classify(e, super::notices::PROFILE_BACKUP))?;
            }
            let mut next = cfg.with_routing(&profile);
            next.active_profile = Some(target.id.clone());
            next.validate()?;
            save_config_checked(&store, &next)?;
            Ok(json!({
                "ok": true,
                "source": "disk",
                "active": target.id,
                "name": profile.name,
            }))
        }
        ProfilesAction::Create(name) => {
            let (store, mut cfg, _) = load_config(data_dir)?;
            let lib = ProfileLibrary::with_session_key(data_dir, store.session_key());
            let profile = cfg.routing_profile(&name);
            let id = lib
                .create(&name, &profile)
                .map_err(|e| super::notices::classify(e, super::notices::SAVE))?;
            cfg.active_profile = Some(id.clone());
            if let Err(err) = save_config_checked(&store, &cfg) {
                let _ = lib.delete(&id);
                return Err(err);
            }
            let (reloaded, reload_error) = try_ipc_reload(data_dir);
            Ok(json!({
                "ok": true,
                "id": id,
                "name": name,
                "reloaded": reloaded,
                "reload_error": reload_error,
            }))
        }
        ProfilesAction::Delete(q) => {
            let (store, cfg, _) = load_config(data_dir)?;
            let lib = ProfileLibrary::with_session_key(data_dir, store.session_key());
            let list = lib
                .list()
                .map_err(|e| super::notices::classify(e, super::notices::DATA_ACCESS))?;
            let idx = resolve_index(&q, list.iter().map(|p| (p.id.as_str(), p.name.as_str())))?;
            let id = list[idx].id.clone();
            if let Ok(report) = ipc::status(data_dir, Duration::from_millis(500)) {
                ensure!(
                    report.active_profile.as_deref() != Some(id.as_str()),
                    super::notices::PROFILE_ACTIVE
                );
            }
            ensure!(
                cfg.active_profile.as_deref() != Some(id.as_str()),
                super::notices::PROFILE_ACTIVE
            );
            lib.delete(&id)
                .map_err(|e| super::notices::classify(e, super::notices::PROFILE_CLEANUP))?;
            Ok(json!({
                "ok": true,
                "removed_id": id,
            }))
        }
    }
}

fn cmd_connections(data_dir: &Path, limit: usize) -> Result<Value> {
    let limit = limit.clamp(1, MAX_CONNECTION_RECORDS);
    match ipc::send(
        data_dir,
        &Request::Connections { limit },
        ipc::QUERY_TIMEOUT,
    )
    .map_err(ipc_failure_to_err)?
    {
        Reply::Connections(report) => Ok(json!({
            "ok": true,
            "active": report.active,
            "total": report.total,
            "records": report.records,
        })),
        _ => Err(anyhow!(Problem::new(tr::unknown_option, codes::PROTOCOL))),
    }
}

fn cmd_logs(data_dir: &Path, limit: usize) -> Result<Value> {
    let limit = limit.clamp(1, MAX_LOG_ENTRIES);
    match ipc::send(data_dir, &Request::LogTail { limit }, ipc::QUERY_TIMEOUT)
        .map_err(ipc_failure_to_err)?
    {
        Reply::Logs {
            entries,
            total_recorded,
        } => Ok(json!({
            "ok": true,
            "total_recorded": total_recorded,
            "entries": entries,
        })),
        _ => Err(anyhow!(Problem::new(tr::unknown_option, codes::PROTOCOL))),
    }
}

fn cmd_hits(data_dir: &Path) -> Result<Value> {
    match ipc::send(data_dir, &Request::RuleHits, ipc::QUERY_TIMEOUT).map_err(ipc_failure_to_err)? {
        Reply::RuleHits(report) => Ok(json!({
            "ok": true,
            "default_hits": report.default_hits,
            "hits": report.hits,
        })),
        _ => Err(anyhow!(Problem::new(tr::unknown_option, codes::PROTOCOL))),
    }
}

fn cmd_wifi(action: WifiAction) -> Result<Value> {
    let backend = wifi::backend();
    match action {
        WifiAction::Status => match wifi::snapshot(&*backend) {
            Ok(snap) => Ok(json!({
                "ok": true,
                "reason": snap.reason,
                "adapters": snap.adapters,
            })),
            Err(reason) => Ok(json!({
                "ok": true,
                "reason": reason,
                "adapters": [],
            })),
        },
        WifiAction::Connect {
            adapter_id,
            network_id,
        } => {
            let outcome = wifi::reconnect(&*backend, &adapter_id, &network_id);
            Ok(json!({
                "ok": true,
                "action": "connect",
                "adapter_id": adapter_id,
                "network_id": network_id,
                "outcome": format!("{outcome:?}"),
            }))
        }
        WifiAction::Disconnect { adapter_id } => {
            let outcome = wifi::disconnect(&*backend, &adapter_id);
            Ok(json!({
                "ok": true,
                "action": "disconnect",
                "adapter_id": adapter_id,
                "outcome": format!("{outcome:?}"),
            }))
        }
    }
}

fn parse_host_port(raw: &str) -> Option<(String, u16)> {
    if raw.is_empty() || raw.len() > 256 || raw.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return None;
    }
    let parse_port = |s: &str| -> Option<u16> {
        (!s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
            .then(|| s.parse::<u16>().ok())?
            .filter(|&p| p > 0)
    };
    if let Some(inner) = raw.strip_prefix('[') {
        let (host, tail) = inner.split_once(']')?;
        let ip = host.parse::<std::net::Ipv6Addr>().ok()?;
        let port = parse_port(tail.strip_prefix(':')?)?;
        return Some((ip.to_string(), port));
    }
    let (host, port_str) = raw.rsplit_once(':')?;
    if host.is_empty() || host.contains(':') {
        return None;
    }
    let port = parse_port(port_str)?;
    Some((host.to_owned(), port))
}

fn resolve_ips(host: &str, port: u16) -> Result<(Vec<SocketAddr>, u64)> {
    let start = Instant::now();
    let mut out = Vec::new();
    for addr in (host, port)
        .to_socket_addrs()
        .context("DNS resolution failed")?
    {
        if out.len() < MAX_DNS_RESULTS && !out.contains(&addr) {
            out.push(addr);
        }
    }
    ensure!(!out.is_empty(), "DNS resolution returned no addresses");
    let ms = start.elapsed().as_millis().min(u128::from(u64::MAX)) as u64;
    Ok((out, ms))
}

fn tcp_probe(host: &str, port: u16, timeout: Duration) -> Result<(IpAddr, u64), &'static str> {
    let (addrs, _) = resolve_ips(host, port).map_err(|_| "resolve_failed")?;
    let deadline = Instant::now() + timeout;
    let total = addrs.len();
    let mut last = "connect_failed";
    for (idx, addr) in addrs.into_iter().enumerate() {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err("timeout");
        }
        let share = left / (total - idx) as u32;
        let start = Instant::now();
        match TcpStream::connect_timeout(&addr, share) {
            Ok(_) => {
                let ms = start.elapsed().as_millis().min(u128::from(u64::MAX)) as u64;
                return Ok((addr.ip(), ms));
            }
            Err(err) if err.kind() == std::io::ErrorKind::TimedOut => last = "timeout",
            Err(err) if err.kind() == std::io::ErrorKind::ConnectionRefused => last = "refused",
            Err(_) => last = "connect_failed",
        }
    }
    Err(last)
}

fn cmd_tools(action: ToolsAction) -> Result<Value> {
    match action {
        ToolsAction::Ports { filter, limit } => {
            let needle = filter.as_deref().map(|s| s.trim().to_ascii_lowercase());
            let mut apps: Vec<_> = capture_app_snapshot(&[])
                .into_iter()
                .filter(|app| {
                    let Some(q) = needle.as_deref().filter(|s| !s.is_empty()) else {
                        return true;
                    };
                    app.name.to_ascii_lowercase().contains(q)
                        || app.path.to_ascii_lowercase().contains(q)
                        || app.ports.iter().any(|p| p.port.to_string().contains(q))
                })
                .collect();
            let total = apps.len();
            apps.truncate(limit);
            let rows: Vec<_> = apps
                .into_iter()
                .map(|app| {
                    let ports: Vec<_> = app
                        .ports
                        .into_iter()
                        .map(|p| {
                            json!({
                                "protocol": p.protocol,
                                "port": p.port,
                                "is_listen": p.is_listen,
                            })
                        })
                        .collect();
                    json!({
                        "name": app.name,
                        "path": app.path,
                        "pids": app.pids,
                        "proxy_core": app.proxy_core,
                        "socket_count": app.socket_count,
                        "ports": ports,
                        "interfaces": app.interfaces,
                    })
                })
                .collect();
            Ok(json!({
                "ok": true,
                "total": total,
                "count": rows.len(),
                "apps": rows,
            }))
        }
        ToolsAction::Dns { host } => {
            let (addrs, ms) = resolve_ips(&host, 0)?;
            let ips: Vec<_> = addrs.into_iter().map(|a| a.ip().to_string()).collect();
            Ok(json!({
                "ok": true,
                "host": host,
                "ips": ips,
                "elapsed_ms": ms,
            }))
        }
        ToolsAction::Ping { target } => {
            let (host, port) = parse_host_port(&target).ok_or(UNKNOWN)?;
            match tcp_probe(&host, port, TCP_TIMEOUT) {
                Ok((ip, ms)) => Ok(json!({
                    "ok": true,
                    "target": target,
                    "reachable": true,
                    "ip": ip.to_string(),
                    "elapsed_ms": ms,
                })),
                Err(kind) => Ok(json!({
                    "ok": true,
                    "target": target,
                    "reachable": false,
                    "elapsed_ms": Value::Null,
                    "error": kind,
                })),
            }
        }
    }
}

fn read_bounded_utf8(path: &Path, max_bytes: usize) -> Result<String> {
    #[cfg(unix)]
    let file = {
        use std::os::unix::fs::OpenOptionsExt;
        std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path)
            .map_err(|e| anyhow::Error::new(e).context(super::notices::DATA_ACCESS))?
    };
    #[cfg(not(unix))]
    let file = {
        let meta = path
            .symlink_metadata()
            .map_err(|e| anyhow::Error::new(e).context(super::notices::DATA_ACCESS))?;
        ensure!(
            !meta.file_type().is_symlink() && meta.is_file(),
            super::notices::DATA_ACCESS
        );
        std::fs::File::open(path)
            .map_err(|e| anyhow::Error::new(e).context(super::notices::DATA_ACCESS))?
    };
    let meta = file
        .metadata()
        .map_err(|e| anyhow::Error::new(e).context(super::notices::DATA_ACCESS))?;
    ensure!(meta.is_file(), super::notices::DATA_ACCESS);
    let mut buf = Vec::new();
    file.take(max_bytes as u64 + 1)
        .read_to_end(&mut buf)
        .map_err(|e| anyhow::Error::new(e).context(super::notices::DATA_ACCESS))?;
    ensure!(
        buf.len() <= max_bytes,
        proxyfilter_core::issue::Issue::ProfileSize
    );
    String::from_utf8(buf).map_err(|e| {
        anyhow::Error::new(e).context(Problem::new(crate::i18n::problem::corrupt, "PF3000"))
    })
}

fn cmd_config(data_dir: &Path, action: ConfigAction) -> Result<Value> {
    match action {
        ConfigAction::Show => {
            let (_, cfg, encrypted) = load_config(data_dir)?;
            Ok(json!({
                "ok": true,
                "encrypted": encrypted,
                "config": redact_config(&cfg),
            }))
        }
        ConfigAction::Validate => {
            let (_, cfg, encrypted) = load_config(data_dir)?;
            cfg.validate()?;
            Ok(json!({
                "ok": true,
                "valid": true,
                "encrypted": encrypted,
                "schema_version": cfg.schema_version,
                "rules_count": cfg.rules.len(),
                "proxies_count": cfg.proxies.len(),
                "ports_count": cfg.proxy_ports.len(),
            }))
        }
        ConfigAction::Export(path) => {
            let (store, cfg, _) = load_config(data_dir)?;
            let lib = ProfileLibrary::with_session_key(data_dir, store.session_key());
            let preferences = store
                .load_preferences_with_warning()
                .map(|(p, _)| p)
                .unwrap_or_default();
            let ui_prefs_path = data_dir.join("ui_prefs.toml");
            let ui_prefs = if ui_prefs_path.is_file() {
                read_bounded_utf8(&ui_prefs_path, MAX_UI_PREFS_BYTES).unwrap_or_default()
            } else {
                String::new()
            };
            let mut profiles = Vec::new();
            for info in lib.list()? {
                if info.error.is_some() {
                    continue;
                }
                let active = cfg.active_profile.as_deref() == Some(info.id.as_str());
                let profile = if active {
                    cfg.routing_profile(&info.name)
                } else {
                    lib.load(&info.id)?
                };
                profiles.push(BundleProfile { profile, active });
            }
            let profile_count = profiles.len();
            let text = encode_bundle(&ConfigBundle {
                config: cfg,
                preferences,
                profiles,
                ui_prefs,
            })?;
            let bytes = text.len();
            if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
                std::fs::create_dir_all(parent)
                    .map_err(|e| anyhow::Error::new(e).context(super::notices::SAVE))?;
            }
            crate::core::write_private(&path, text.as_bytes())
                .map_err(|e| anyhow::Error::new(e).context(super::notices::SAVE))?;
            Ok(json!({
                "ok": true,
                "path": path.to_string_lossy(),
                "bytes": bytes,
                "profiles_count": profile_count,
                "plaintext_warning": true,
            }))
        }
        ConfigAction::Import(path) => {
            let raw = read_bounded_utf8(&path, MAX_BUNDLE_BYTES)?;
            let bundle = decode_bundle(&raw)?;
            let (store, encrypted) = open_store(data_dir)?;
            let lib = ProfileLibrary::with_session_key(data_dir, store.session_key());
            let mut names: Vec<String> = lib.list()?.into_iter().map(|p| p.name).collect();
            let mut created = Vec::new();
            let mut cfg = bundle.config;
            let applied = (|| -> Result<()> {
                for entry in &bundle.profiles {
                    ensure!(names.len() < MAX_PROFILES, super::notices::PROFILE_LIMIT);
                    let name = free_profile_name(&entry.profile.name, &names);
                    let id = lib
                        .create(&name, &entry.profile)
                        .map_err(|e| super::notices::classify(e, super::notices::SAVE))?;
                    names.push(name);
                    created.push(id.clone());
                    if entry.active {
                        cfg.active_profile = Some(id);
                    }
                }
                cfg.validate()?;
                save_config_checked(&store, &cfg)?;
                Ok(())
            })();
            if let Err(err) = applied {
                for id in &created {
                    let _ = lib.delete(id);
                }
                return Err(err);
            }
            let imported = created.len();
            let _ = store.save_preferences(&bundle.preferences);
            if !bundle.ui_prefs.is_empty() {
                std::fs::create_dir_all(data_dir)?;
                let _ = proxyfilter_core::config::atomic_write(
                    &data_dir.join("ui_prefs.toml"),
                    bundle.ui_prefs.as_bytes(),
                );
            }
            let (reloaded, reload_error) = try_ipc_reload(data_dir);
            Ok(json!({
                "ok": true,
                "path": path.to_string_lossy(),
                "encrypted": encrypted,
                "rules_count": cfg.rules.len(),
                "proxies_count": cfg.proxies.len(),
                "profiles_imported": imported,
                "reloaded": reloaded,
                "reload_error": reload_error,
            }))
        }
    }
}

fn cmd_autostart(data_dir: &Path, action: AutostartAction) -> Result<Value> {
    use crate::service::{self, BootStart};
    let data_dir = std::path::absolute(data_dir)?;
    let on = action == AutostartAction::On;
    let outcome = match action {
        AutostartAction::Status => None,
        AutostartAction::On | AutostartAction::Off => {
            Some(service::set_boot_start(on, &data_dir).map_err(service::ServiceError::report)?)
        }
    };
    let needs_admin = outcome == Some(BootStart::NeedsAdmin);
    let command = match (needs_admin, on) {
        (true, true) => service::manual_install_command(&data_dir),
        (true, false) => service::manual_uninstall_command(&data_dir),
        (false, _) => None,
    };
    Ok(json!({
        "ok": true,
        "sign_in_entry": service::sign_in_entry(),
        "boot_service": format!("{:?}", service::query_status()),
        "needs_admin": needs_admin,
        "sign_in_only": outcome == Some(BootStart::SignInOnly),
        "admin_command": command,
    }))
}

fn ensure_cli_script_run_allowed(
    data_dir: &Path,
    elevated: bool,
    admin_only: impl Fn(&Path) -> bool,
) -> Result<()> {
    ensure!(
        crate::core::startup_scripts::allows_direct_execution(data_dir, elevated, admin_only),
        Problem::new(crate::i18n::problem::permission, "PF0001")
    );
    Ok(())
}

fn cmd_scripts(data_dir: &Path, action: ScriptsAction) -> Result<Value> {
    use crate::core::startup_scripts::{
        self, clamp_script, config_path, last_results, load_config, new_script_id,
        run_script_blocking, save_config, validate_script, StartupScript, MAX_SCRIPTS,
        MAX_SCRIPT_CONTENT_BYTES,
    };
    let autostart_enabled = crate::service::sign_in_entry();
    let load_scripts = |dir: &Path| {
        load_config(dir).map_err(|e| super::notices::classify(e, super::notices::CONFIG_READ))
    };
    let save_scripts = |dir: &Path, cfg: &startup_scripts::StartupScriptsConfig| {
        save_config(dir, cfg).map_err(|e| super::notices::classify(e, super::notices::SAVE))
    };
    match action {
        ScriptsAction::Status => {
            let cfg = load_scripts(data_dir)?;
            Ok(json!({
                "ok": true,
                "enabled": cfg.enabled,
                "count": cfg.items.len(),
                "enabled_count": cfg.items.iter().filter(|s| s.enabled).count(),
                "boot_service_enabled": crate::service::is_boot_service_enabled(),
                "autostart_enabled": autostart_enabled,
                "config_path": config_path(data_dir).to_string_lossy(),
                "last_results": last_results(),
            }))
        }
        ScriptsAction::List => {
            let cfg = load_scripts(data_dir)?;
            let items: Vec<Value> = cfg
                .items
                .iter()
                .map(|s| {
                    json!({
                        "id": s.id,
                        "name": s.name,
                        "enabled": s.enabled,
                        "shell": s.shell,
                        "working_dir": s.working_dir,
                        "delay_secs": s.delay_secs,
                        "timeout_secs": s.timeout_secs,
                        "content_bytes": s.content.len(),
                        "content": s.content,
                    })
                })
                .collect();
            Ok(json!({
                "ok": true,
                "enabled": cfg.enabled,
                "items": items,
            }))
        }
        ScriptsAction::Enable(target) => {
            let mut cfg = load_scripts(data_dir)?;
            if let Some(query) = target {
                let idx = resolve_index(
                    &query,
                    cfg.items.iter().map(|s| (s.id.as_str(), s.name.as_str())),
                )?;
                cfg.items[idx].enabled = true;
                let id = cfg.items[idx].id.clone();
                let name = cfg.items[idx].name.clone();
                save_scripts(data_dir, &cfg)?;
                Ok(json!({ "ok": true, "id": id, "name": name, "enabled": true }))
            } else {
                cfg.enabled = true;
                save_scripts(data_dir, &cfg)?;
                Ok(json!({ "ok": true, "enabled": true }))
            }
        }
        ScriptsAction::Disable(target) => {
            let mut cfg = load_scripts(data_dir)?;
            if let Some(query) = target {
                let idx = resolve_index(
                    &query,
                    cfg.items.iter().map(|s| (s.id.as_str(), s.name.as_str())),
                )?;
                cfg.items[idx].enabled = false;
                let id = cfg.items[idx].id.clone();
                let name = cfg.items[idx].name.clone();
                save_scripts(data_dir, &cfg)?;
                Ok(json!({ "ok": true, "id": id, "name": name, "enabled": false }))
            } else {
                cfg.enabled = false;
                save_scripts(data_dir, &cfg)?;
                Ok(json!({ "ok": true, "enabled": false }))
            }
        }
        ScriptsAction::Add(args) => {
            let mut cfg = load_scripts(data_dir)?;
            ensure!(
                cfg.items.len() < MAX_SCRIPTS,
                super::notices::CONFIG_INVALID
            );
            let content = if let Some(body) = args.content {
                body
            } else if let Some(path) = args.file {
                read_bounded_utf8(&path, MAX_SCRIPT_CONTENT_BYTES)?
            } else {
                bail!(UNKNOWN);
            };
            let mut script = StartupScript {
                id: new_script_id(&cfg.items),
                name: args.name,
                enabled: args.enabled,
                shell: args.shell,
                content,
                working_dir: args.working_dir,
                delay_secs: args.delay_secs,
                timeout_secs: args.timeout_secs,
            };
            clamp_script(&mut script);
            validate_script(&script)
                .map_err(|e| super::notices::classify(e, super::notices::CONFIG_INVALID))?;
            let id = script.id.clone();
            let name = script.name.clone();
            cfg.items.push(script);
            save_scripts(data_dir, &cfg)?;
            Ok(json!({
                "ok": true,
                "id": id,
                "name": name,
                "count": cfg.items.len(),
            }))
        }
        ScriptsAction::Remove(query) => {
            let mut cfg = load_scripts(data_dir)?;
            let idx = resolve_index(
                &query,
                cfg.items.iter().map(|s| (s.id.as_str(), s.name.as_str())),
            )?;
            let removed = cfg.items.remove(idx);
            save_scripts(data_dir, &cfg)?;
            Ok(json!({
                "ok": true,
                "id": removed.id,
                "name": removed.name,
                "count": cfg.items.len(),
            }))
        }
        ScriptsAction::Run(query) => {
            ensure_cli_script_run_allowed(
                data_dir,
                proxyfilter_engine::is_process_elevated(),
                crate::service::admin_only,
            )?;
            let cfg = load_scripts(data_dir)?;
            let idx = resolve_index(
                &query,
                cfg.items.iter().map(|s| (s.id.as_str(), s.name.as_str())),
            )?;
            let script = &cfg.items[idx];
            let res = run_script_blocking(script);
            startup_scripts::record_result(res.clone());
            Ok(json!({
                "ok": true,
                "script_id": res.script_id,
                "name": script.name,
                "exit_code": res.exit_code,
                "timed_out": res.timed_out,
                "duration_ms": res.duration_ms,
                "stdout": res.stdout,
                "stderr": res.stderr,
                "error": res.error,
                "ran_at_epoch_ms": res.ran_at_epoch_ms,
            }))
        }
    }
}

fn cmd_encryption_status(data_dir: &Path) -> Result<Value> {
    let encrypted = PersistenceStore::new(data_dir)
        .is_encrypted()
        .unwrap_or(false);
    let passphrase_file_configured = crate::core::passphrase::env_passphrase_file().is_some();
    Ok(json!({
        "ok": true,
        "encrypted": encrypted,
        "passphrase_file_configured": passphrase_file_configured,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_host_port_handles_ipv4_domain_and_ipv6() {
        assert_eq!(
            parse_host_port("baidu.com:80"),
            Some(("baidu.com".into(), 80))
        );
        assert_eq!(parse_host_port("[::1]:8080"), Some(("::1".into(), 8080)));
        assert_eq!(parse_host_port("baidu.com:0"), None);
        assert_eq!(parse_host_port("baidu.com"), None);
        assert_eq!(parse_host_port("bad host:80"), None);
    }

    #[test]
    fn engine_mode_parser_accepts_canonical_and_short_names() {
        assert_eq!(parse_engine_mode("tun").unwrap(), EngineMode::Tun);
        assert_eq!(
            parse_engine_mode("mixed").unwrap(),
            EngineMode::MixedInbound
        );
        assert_eq!(
            parse_engine_mode("MixedInbound").unwrap(),
            EngineMode::MixedInbound
        );
        assert_eq!(
            parse_engine_mode("nftables").unwrap(),
            EngineMode::NftRedirect
        );
        assert!(parse_engine_mode("nonexistent").is_err());
    }

    #[test]
    fn redact_config_never_exposes_passwords_or_auth() {
        let mut cfg = proxyfilter_core::AppConfig {
            mixed_auth: Some(proxyfilter_core::PortAuth {
                username: "admin".into(),
                password: ["super", "-secret-pw"].concat(),
            }),
            ..Default::default()
        };
        cfg.proxies.push(ProxyNode {
            ipsec_psk: None,
            id: "p1".into(),
            name: "node1".into(),
            protocol: ProxyProtocol::Socks5,
            host: "127.0.0.1".into(),
            port: 1080,
            username: Some("alice".into()),
            password: Some(["node", "-pass-999"].concat()),
            cipher: None,
            tls_skip_verify: false,
            tls_fragment: false,
            supports_udp: true,
            bind_nic_id: None,
            dns: Vec::new(),
            tags: Vec::new(),
            latency_ms: None,
            healthy: false,
        });
        let text = serde_json::to_string(&redact_config(&cfg)).unwrap();
        assert!(!text.contains(&["super", "-secret-pw"].concat()));
        assert!(!text.contains(&["node", "-pass-999"].concat()));
        assert!(text.contains("\"has_auth\":true"));
        assert!(text.contains("\"has_mixed_auth\":true"));
    }

    #[test]
    fn scripts_subcommand_parses_all_actions() {
        use crate::core::cli::{Invocation, Options};
        let cases: &[&[&str]] = &[
            &["scripts", "status"],
            &["scripts", "list"],
            &["scripts", "enable"],
            &["scripts", "enable", "s1"],
            &["scripts", "disable"],
            &["scripts", "disable", "s1"],
            &[
                "scripts",
                "add",
                "--name",
                "init",
                "--shell",
                "sh",
                "--content",
                "echo ok",
                "--delay",
                "5",
                "--timeout",
                "15",
            ],
            &["scripts", "remove", "s1"],
            &["scripts", "run", "s1"],
        ];
        for args in cases {
            let parsed = Options::parse(args.iter().map(OsString::from)).unwrap();
            assert!(
                matches!(parsed, Invocation::Command(_)),
                "expected command for {args:?}"
            );
        }
        assert!(Options::parse(
            [
                "scripts",
                "add",
                "--name",
                "bad",
                "--content",
                "a",
                "--file",
                "b"
            ]
            .into_iter()
            .map(OsString::from),
        )
        .is_err());
    }

    #[test]
    fn autostart_reads_as_status_unless_told_to_change() {
        let action = |words: &[&str]| {
            let rest = words.iter().map(std::ffi::OsString::from).collect();
            match super::parse_command("autostart", rest, None).map(|cmd| cmd.action) {
                Ok(super::CliAction::Autostart(action)) => Some(action),
                _ => None,
            }
        };
        assert_eq!(action(&[]), Some(super::AutostartAction::Status));
        assert_eq!(action(&["on"]), Some(super::AutostartAction::On));
        assert_eq!(
            action(&["off", "--data-dir", "x"]),
            Some(super::AutostartAction::Off)
        );
        assert_eq!(action(&["on", "off"]), None);
        assert_eq!(action(&["--force"]), None);
    }

    #[test]
    fn offline_rule_and_proxy_edits_sync_active_profile_and_preserve_on_switch() {
        let dir = tempfile::tempdir().unwrap();
        let run = |sub: &str, args: &[&str]| {
            let cmd = parse_command(
                sub,
                args.iter().map(OsString::from).collect(),
                Some(dir.path().to_path_buf()),
            )
            .unwrap();
            match cmd.action {
                CliAction::Profiles(a) => cmd_profiles(&cmd.data_dir, a),
                CliAction::Rules(a) => cmd_rules(&cmd.data_dir, a),
                CliAction::Proxies(a) => cmd_proxies(&cmd.data_dir, a),
                CliAction::Engine(a) => cmd_engine(&cmd.data_dir, a),
                _ => unreachable!(),
            }
        };

        run("profiles", &["create", "work"]).unwrap();
        run(
            "proxies",
            &[
                "add",
                "--name",
                "hk1",
                "--protocol",
                "socks5",
                "--host",
                "127.0.0.1",
                "--port",
                "1080",
            ],
        )
        .unwrap();
        run(
            "rules",
            &["add", "--domain", "example.com", "--action", "block"],
        )
        .unwrap();

        // Create and switch to a clean second profile, then switch back to `work`.
        let store = PersistenceStore::new(dir.path());
        let lib = ProfileLibrary::with_session_key(dir.path(), store.session_key());
        let home_id = lib
            .create(
                "home",
                &proxyfilter_core::AppConfig::default().routing_profile("home"),
            )
            .unwrap();
        run("profiles", &["switch", &home_id]).unwrap();
        assert!(store.load_or_default().unwrap().rules.is_empty());

        run("profiles", &["switch", "work"]).unwrap();
        let restored = store.load_or_default().unwrap();
        assert_eq!(restored.proxies.len(), 1);
        assert_eq!(restored.rules.len(), 1);
        assert_eq!(restored.rules[0].domains, vec!["example.com"]);
    }

    #[test]
    fn offline_engine_mode_and_profile_errors_report_typed_pf_codes() {
        let dir = tempfile::tempdir().unwrap();
        let unavailable = if cfg!(target_os = "macos") {
            "nft"
        } else {
            "pf"
        };
        let err = cmd_engine(
            dir.path(),
            EngineAction::Mode(parse_engine_mode(unavailable).unwrap()),
        )
        .unwrap_err();
        assert_eq!(Problem::from_error(&err).code(), "PF1026");

        cmd_profiles(dir.path(), ProfilesAction::Create("active-prof".into())).unwrap();
        let del_err =
            cmd_profiles(dir.path(), ProfilesAction::Delete("active-prof".into())).unwrap_err();
        assert_eq!(Problem::from_error(&del_err).code(), "PF1032");
    }

    #[test]
    fn free_profile_name_folds_unicode_case_and_whitespace() {
        assert_eq!(
            free_profile_name(
                "Работа",
                &[String::from("  работа  "), String::from("работа (2)")]
            ),
            "Работа (3)"
        );
    }

    #[test]
    fn elevated_scripts_run_refuses_user_writable_script_list() {
        let dir = tempfile::tempdir().unwrap();
        cmd_scripts(
            dir.path(),
            ScriptsAction::Add(ScriptAddArgs {
                name: "hello".into(),
                shell: crate::core::startup_scripts::ScriptShell::Auto,
                content: Some("echo hi".into()),
                file: None,
                working_dir: None,
                delay_secs: 0,
                timeout_secs: 5,
                enabled: true,
            }),
        )
        .unwrap();

        let denied = ensure_cli_script_run_allowed(dir.path(), true, |_| false).unwrap_err();
        assert_eq!(Problem::from_error(&denied).code(), "PF0001");
        assert!(ensure_cli_script_run_allowed(dir.path(), false, |_| false).is_ok());
        assert!(ensure_cli_script_run_allowed(dir.path(), true, |_| true).is_ok());

        if proxyfilter_engine::is_process_elevated() {
            let err = cmd_scripts(dir.path(), ScriptsAction::Run("hello".into())).unwrap_err();
            assert_eq!(Problem::from_error(&err).code(), "PF0001");
        }
    }
}
