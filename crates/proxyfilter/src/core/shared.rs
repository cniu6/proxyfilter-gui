//! Types the window shows that the web console also sends to its page. The
//! server writes them and the page, built from these same definitions, reads
//! them back, so the two cannot drift apart.
// The command line build sends these and shows none of them.
#![cfg_attr(not(feature = "console"), allow(dead_code))]

use crate::problem::Problem;
use anyhow::{ensure, Result};
use proxyfilter_core::{AppConfig, EngineMode};
use proxyfilter_engine::wifi::{
    ActionOutcome, BackendCapabilities, UnavailableReason, DEFAULT_POLL_SECS,
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

/// A word from a fixed set in the server, kept for as long as the page lives.
#[cfg(any(target_arch = "wasm32", feature = "desktop"))]
fn leaked<'de, D: serde::Deserializer<'de>>(source: D) -> Result<&'static str, D::Error> {
    use parking_lot::Mutex;
    use serde::Deserialize as _;
    use std::collections::BTreeSet;
    use std::sync::OnceLock;
    static WORDS: OnceLock<Mutex<BTreeSet<&'static str>>> = OnceLock::new();
    let text = String::deserialize(source)?;
    let mut set = WORDS.get_or_init(Default::default).lock();
    if let Some(&known) = set.get(text.as_str()) {
        return Ok(known);
    }
    if set.len() >= 256 {
        return Ok("");
    }
    let known: &'static str = Box::leak(text.into_boxed_str());
    set.insert(known);
    Ok(known)
}

// --- commands ---

/// A whole profile or an explicit lifecycle action.
pub enum AppCommand {
    Apply(Box<AppConfig>),
    Switch(EngineMode),
    Start,
    Stop,
}

/// Nonblocking UI status, including accepted work still waiting for a blocking thread.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[cfg_attr(
    any(target_arch = "wasm32", feature = "desktop"),
    derive(serde::Deserialize)
)]
pub enum CommandState {
    Idle,
    Applying,
    Switching,
    Starting,
    Stopping,
    Closing,
}

impl AppCommand {
    pub(crate) fn state(&self) -> CommandState {
        match self {
            Self::Apply(_) => CommandState::Applying,
            Self::Switch(_) => CommandState::Switching,
            Self::Start => CommandState::Starting,
            Self::Stop => CommandState::Stopping,
        }
    }
}

// --- strict mode ---

/// What the settings page shows.
#[derive(Debug, Clone, Copy)]
#[cfg_attr(not(feature = "console"), allow(dead_code))]
#[derive(serde::Serialize)]
#[cfg_attr(
    any(target_arch = "wasm32", feature = "desktop"),
    derive(serde::Deserialize)
)]
pub(crate) struct StrictStatus {
    pub supported: bool,
    pub on: bool,
    /// Traffic is currently let through because we are routing it.
    pub routing: bool,
}

// --- one-shot checks ---

/// What the engine page shows next to the Test button.
#[derive(Clone, Debug, serde::Serialize)]
#[cfg_attr(
    any(target_arch = "wasm32", feature = "desktop"),
    derive(serde::Deserialize)
)]
pub(crate) enum ExitCheck {
    Running,
    Found {
        ip: IpAddr,
        ms: u32,
        route: Option<ExitRoute>,
    },
    Failed {
        problem: Problem,
        route: Option<ExitRoute>,
    },
}

/// Where the current rules sent an exit check, as the connection list records it.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
#[cfg_attr(
    any(target_arch = "wasm32", feature = "desktop"),
    derive(serde::Deserialize)
)]
pub(crate) struct ExitRoute {
    pub source: proxyfilter_core::RuleSource,
    pub rule: String,
    /// The record's action label: direct, a node, a group or block.
    pub action: String,
    pub failure: Option<proxyfilter_core::FailureReason>,
}

/// Default direct TCP reachability target (no payload, bare connect).
pub(crate) const DEFAULT_CHECK_TARGET: &str = "baidu.com:80";

/// Parse `host:port` or `[ipv6]:port`, rejecting port 0, control characters,
/// any whitespace, empty hosts, and inputs longer than 256 bytes.
pub(crate) fn parse_host_port(raw: &str) -> Option<(String, u16)> {
    if raw.is_empty() || raw.len() > 256 {
        return None;
    }
    if raw.chars().any(|c| c.is_control() || c.is_whitespace()) {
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
    let valid_host = host.trim_end_matches('.').split('.').all(|label| {
        !label.is_empty()
            && label.len() <= 63
            && label
                .chars()
                .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_'))
    });
    if !valid_host {
        return None;
    }
    let port = parse_port(port_str)?;
    Some((host.to_owned(), port))
}

/// Addresses the system resolver returned, in its order and without repeats.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
#[cfg_attr(
    any(target_arch = "wasm32", feature = "desktop"),
    derive(serde::Deserialize)
)]
pub(crate) struct Resolved {
    pub ips: Vec<IpAddr>,
    pub ms: u32,
}

/// The address that accepted the connection and how long that took.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[cfg_attr(
    any(target_arch = "wasm32", feature = "desktop"),
    derive(serde::Deserialize)
)]
pub(crate) struct Reached {
    pub ip: IpAddr,
    pub ms: u32,
}

/// Only one meter is attached to a flow, alongside the shared accounting guard.
#[derive(Default, Clone, Copy)]
#[cfg_attr(not(feature = "console"), allow(dead_code))]
#[derive(serde::Serialize)]
#[cfg_attr(
    any(target_arch = "wasm32", feature = "desktop"),
    derive(serde::Deserialize)
)]
pub(crate) struct PortStats {
    pub running: bool,
    pub active: u64,
    #[serde(default)]
    pub active_tcp: u64,
    #[serde(default)]
    pub active_udp: u64,
    #[serde(default)]
    pub total_tcp: u64,
    #[serde(default)]
    pub total_udp: u64,
    #[serde(default)]
    pub rejected: u64,
    pub up_bytes: u64,
    pub down_bytes: u64,
    pub up_bps: u64,
    pub down_bps: u64,
}

// --- Wi-Fi ---

/// Latest direct TCP connectivity probe state shown to the user.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize)]
#[cfg_attr(
    any(target_arch = "wasm32", feature = "desktop"),
    derive(serde::Deserialize)
)]
pub enum ConnectivityState {
    #[default]
    Idle,
    Checking,
    Reachable(u32),
    Unreachable(u8),
}

/// Runtime status reported to the view. Errors are stable reason codes, never
/// raw OS strings, command output, profile names or paths.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[cfg_attr(
    any(target_arch = "wasm32", feature = "desktop"),
    derive(serde::Deserialize)
)]
pub struct WifiStatus {
    pub enabled: bool,
    pub poll_secs: u16,
    pub check_connectivity: bool,
    pub check_target: String,
    pub connectivity: ConnectivityState,
    pub pending: bool,
    /// Per-adapter in-flight action target: `Some(net_id)` when connecting to a
    /// saved profile, `None` when disconnecting that adapter.
    pub pending_targets: HashMap<String, Option<String>>,
    pub last_outcome: Option<ActionOutcome>,
    pub last_error: Option<UnavailableReason>,
    pub capabilities: BackendCapabilities,
}

/// Persisted settings. `enabled` defaults to false; absent/corrupt files yield
/// defaults in memory without ever overwriting the original on disk.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WifiConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "default_poll")]
    pub poll_secs: u16,
    #[serde(default = "default_check_connectivity")]
    pub check_connectivity: bool,
    #[serde(default = "default_check_target")]
    pub check_target: String,
    /// Per adapter key (opaque adapter id) -> ordered saved-network ids. Index
    /// order is priority: earlier entries are preferred.
    #[serde(default)]
    pub adapters: Vec<AdapterPreference>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AdapterPreference {
    pub id: String,
    pub networks: Vec<String>,
}

pub(crate) fn default_poll() -> u16 {
    DEFAULT_POLL_SECS
}

pub(crate) fn default_check_connectivity() -> bool {
    true
}

pub(crate) fn default_check_target() -> String {
    DEFAULT_CHECK_TARGET.to_owned()
}

impl Default for WifiConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            poll_secs: DEFAULT_POLL_SECS,
            check_connectivity: default_check_connectivity(),
            check_target: default_check_target(),
            adapters: Vec::new(),
        }
    }
}

/// Stable save failures; the UI maps these to localized text, never to raw IO.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[cfg_attr(
    any(target_arch = "wasm32", feature = "desktop"),
    derive(serde::Deserialize)
)]
pub enum SaveError {
    UnsafePath,
    Encode,
    Io,
}

// --- IP lookup ---

/// A two-letter ISO 3166-1 alpha-2 code, used only to derive a display flag.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[cfg_attr(
    any(target_arch = "wasm32", feature = "desktop"),
    derive(serde::Deserialize)
)]
pub(crate) struct CountryCode([u8; 2]);

impl CountryCode {
    /// Accept the upper-case code and the common lower-case form; reject names,
    /// longer strings and non-ASCII text from third-party responses.
    pub(crate) fn parse(raw: &str) -> Option<Self> {
        let mut bytes = [0u8; 2];
        let trimmed = raw.trim();
        if trimmed.len() != 2 || !trimmed.bytes().all(|b| b.is_ascii_alphabetic()) {
            return None;
        }
        bytes.copy_from_slice(trimmed.as_bytes());
        bytes.make_ascii_uppercase();
        Some(Self(bytes))
    }

    /// The two upper-case letters.
    pub(crate) fn as_str(&self) -> &str {
        std::str::from_utf8(&self.0).unwrap_or_default()
    }

    /// Unicode regional-indicator pair for an ISO alpha-2 code.
    #[cfg(test)]
    pub(crate) fn flag(self) -> String {
        self.0
            .iter()
            .map(|b| char::from_u32(0x1F1E6 + u32::from(*b - b'A')).unwrap_or('\u{FFFD}'))
            .collect()
    }
}

/// Attribution fields rendered by the view in the current language.
#[derive(Clone, Debug, Default, serde::Serialize)]
#[cfg_attr(
    any(target_arch = "wasm32", feature = "desktop"),
    derive(serde::Deserialize)
)]
pub(crate) struct Attribution {
    pub(crate) country_code: Option<CountryCode>,
    pub(crate) country: Option<String>,
    pub(crate) region: Option<String>,
    pub(crate) city: Option<String>,
    pub(crate) isp: Option<String>,
    pub(crate) asn: Option<String>,
    /// One of the fixed [`GEO_PROVIDERS`] names, not network input.
    #[cfg_attr(
        any(target_arch = "wasm32", feature = "desktop"),
        serde(deserialize_with = "leaked")
    )]
    pub(crate) provider: proxyfilter_engine::Word,
}

/// Where an address shown beside a node is, as far as is known right now.
#[derive(Clone, Debug, serde::Serialize)]
#[cfg_attr(
    any(target_arch = "wasm32", feature = "desktop"),
    derive(serde::Deserialize)
)]
pub(crate) enum Place {
    /// This computer itself.
    Loopback,
    /// Private, link-local and carrier-grade NAT networks.
    Lan,
    /// Other ranges that have no public location.
    Reserved,
    /// Asked, and no answer yet.
    Pending,
    Failed,
    Known(Attribution),
}

/// Conservative public-address classification. Stable Rust still marks
/// `IpAddr::is_global` unstable, so the non-global ranges are listed explicitly.
/// This is a privacy filter: when in doubt the address stays local.
pub(crate) fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let o = v4.octets();
            if v4.is_private()
                || v4.is_loopback()
                || v4.is_link_local()
                || v4.is_broadcast()
                || v4.is_multicast()
                || v4.is_unspecified()
                || o[0] == 0
                || o[0] >= 240
            {
                return false;
            }
            // CGNAT 100.64/10, documentation 192.0.2/24, 198.51.100/24 and
            // 203.0.113/24, benchmarking 198.18/15, and reserved 192.0.0/24.
            !(o[0] == 100 && (64..=127).contains(&o[1]))
                && !(o[0] == 192 && o[1] == 0 && (o[2] == 2 || o[2] == 0))
                && !(o[0] == 198 && (o[1] == 51 && o[2] == 100))
                && !(o[0] == 203 && o[1] == 0 && o[2] == 113)
                && !(o[0] == 198 && (o[1] == 18 || o[1] == 19))
        }
        IpAddr::V6(v6) => {
            if v6.is_loopback() || v6.is_unspecified() || v6.is_multicast() {
                return false;
            }
            let s = v6.segments();
            // Unique local fc00::/7, link-local fe80::/10, IPv4-mapped addresses
            // must be reclassified by their v4 part.
            if s[0] & 0xfe00 == 0xfc00 || s[0] & 0xffc0 == 0xfe80 {
                return false;
            }
            match v6.to_ipv4_mapped() {
                Some(v4) => is_public(IpAddr::V4(v4)),
                None => {
                    // Only currently allocated global unicast space, excluding
                    // documentation, protocol assignments and 6to4 transitions.
                    (s[0] & 0xe000) == 0x2000
                        && s[0] != 0x2002
                        && !(s[0] == 0x2001 && (s[1] == 0x0db8 || s[1] < 0x200))
                        && !(s[0] == 0x3fff && s[1] < 0x1000)
                }
            }
        }
    }
}

/// What to call an address that is never looked up.
pub(crate) fn local_place(ip: IpAddr) -> Option<Place> {
    if is_public(ip) {
        return None;
    }
    let lan = match ip {
        IpAddr::V4(v4) => {
            let o = v4.octets();
            v4.is_private() || v4.is_link_local() || (o[0] == 100 && (64..=127).contains(&o[1]))
        }
        IpAddr::V6(v6) => {
            let first = v6.segments()[0];
            first & 0xfe00 == 0xfc00 || first & 0xffc0 == 0xfe80
        }
    };
    Some(if ip.is_loopback() {
        Place::Loopback
    } else if lan {
        Place::Lan
    } else {
        Place::Reserved
    })
}

/// `浙江省` reads as `浙江`, `丽水市` as `丽水`.
pub(crate) fn short_name(name: &str) -> &str {
    [
        "壮族自治区",
        "回族自治区",
        "维吾尔自治区",
        "自治区",
        "特别行政区",
        "省",
        "市",
    ]
    .into_iter()
    .find_map(|suffix| name.strip_suffix(suffix))
    .filter(|rest| rest.chars().count() > 1)
    .unwrap_or(name)
}

/// The large Chinese carriers, which databases name many different ways.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Carrier {
    Telecom,
    Unicom,
    Mobile,
    Broadnet,
    Cernet,
}

impl Carrier {
    pub(crate) fn of(isp: &str) -> Option<Self> {
        let name = isp.to_lowercase();
        [
            (Self::Telecom, ["chinanet", "china telecom", "电信"]),
            (Self::Unicom, ["china unicom", "china169", "联通"]),
            (Self::Mobile, ["china mobile", "cmnet", "移动"]),
            (Self::Broadnet, ["china broadnet", "cbnet", "广电"]),
            (
                Self::Cernet,
                ["cernet", "china education and research", "教育网"],
            ),
        ]
        .into_iter()
        .find(|(_, marks)| marks.iter().any(|mark| name.contains(mark)))
        .map(|(carrier, _)| carrier)
    }
}

/// A manual lookup that completed against a third-party service.
#[derive(Clone, Debug, serde::Serialize)]
#[cfg_attr(
    any(target_arch = "wasm32", feature = "desktop"),
    derive(serde::Deserialize)
)]
pub(crate) struct Lookup {
    pub(crate) ip: IpAddr,
    pub(crate) attribution: Attribution,
}

/// Long-lived state of the manual lookup. Structured so a language switch
/// re-renders without repeating the request.
#[derive(Clone, Debug, serde::Serialize)]
#[cfg_attr(
    any(target_arch = "wasm32", feature = "desktop"),
    derive(serde::Deserialize)
)]
pub(crate) enum LookupState {
    Idle,
    Running,
    Found(Lookup),
    /// Locally recognized private, loopback or reserved address: no request was made.
    Local(IpAddr),
    Failed(Problem),
}

/// The two independent public-address checks.
#[derive(Clone, Debug, Default, serde::Serialize)]
#[cfg_attr(
    any(target_arch = "wasm32", feature = "desktop"),
    derive(serde::Deserialize)
)]
pub(crate) struct OwnIps {
    pub(crate) v4: Option<IpAddr>,
    pub(crate) v6: Option<IpAddr>,
    pub(crate) running: bool,
    pub(crate) failed_v4: Option<Problem>,
    pub(crate) failed_v6: Option<Problem>,
}

/// Echo results observed through the selected upstream, separate from its server IPs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize)]
#[cfg_attr(
    any(target_arch = "wasm32", feature = "desktop"),
    derive(serde::Deserialize)
)]
pub(crate) struct NodeIps {
    pub(crate) v4: Option<Ipv4Addr>,
    pub(crate) v6: Option<Ipv6Addr>,
    pub(crate) running: bool,
    pub(crate) failed: bool,
}

/// What one layer of the chain editor's route shows.
#[derive(Clone, Copy, Debug, serde::Serialize)]
#[cfg_attr(
    any(target_arch = "wasm32", feature = "desktop"),
    derive(serde::Deserialize)
)]
pub(crate) enum Layer {
    Untested,
    Testing,
    Passed(u32),
    Failed(Problem),
}

/// What the chain editor shows of hops that need not be saved, as the web
/// console's server sends it.
#[derive(Clone, Debug, Default, serde::Serialize)]
#[cfg_attr(
    any(target_arch = "wasm32", feature = "desktop"),
    derive(serde::Deserialize)
)]
pub(crate) struct DraftView {
    pub(crate) layers: Vec<Layer>,
    pub(crate) exit: NodeIps,
    pub(crate) problem: Option<Problem>,
    /// Where each exit address is.
    pub(crate) places: Vec<(IpAddr, Place)>,
}

// --- startup scripts ---

pub(crate) const MAX_SCRIPTS: usize = 32;

pub(crate) const MAX_SCRIPT_CONTENT_BYTES: usize = 64 * 1024;

pub(crate) const MAX_SCRIPT_NAME_CHARS: usize = 128;

pub(crate) const MAX_SCRIPT_ID_CHARS: usize = 64;

pub(crate) const MAX_DELAY_SECS: u16 = 300;

pub(crate) const MIN_TIMEOUT_SECS: u16 = 1;

pub(crate) const MAX_TIMEOUT_SECS: u16 = 600;

pub(crate) const DEFAULT_TIMEOUT_SECS: u16 = 30;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ScriptShell {
    #[default]
    Auto,
    #[serde(rename = "powershell")]
    PowerShell,
    Cmd,
    Sh,
    Bash,
}

impl ScriptShell {
    #[cfg_attr(not(feature = "console"), allow(dead_code))]
    pub(crate) const ALL: [Self; 5] = [
        Self::Auto,
        Self::PowerShell,
        Self::Cmd,
        Self::Sh,
        Self::Bash,
    ];

    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::PowerShell => "powershell",
            Self::Cmd => "cmd",
            Self::Sh => "sh",
            Self::Bash => "bash",
        }
    }

    pub(crate) fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "auto" => Some(Self::Auto),
            "powershell" | "ps1" | "pwsh" => Some(Self::PowerShell),
            "cmd" | "bat" | "batch" => Some(Self::Cmd),
            "sh" => Some(Self::Sh),
            "bash" => Some(Self::Bash),
            _ => None,
        }
    }

    /// Resolve `Auto` to the platform default interpreter.
    pub(crate) fn effective(self) -> Self {
        match self {
            Self::Auto => {
                if cfg!(windows) {
                    Self::PowerShell
                } else {
                    Self::Sh
                }
            }
            other => other,
        }
    }

    pub(crate) fn extension(self) -> &'static str {
        match self.effective() {
            Self::PowerShell => ".ps1",
            Self::Cmd => ".cmd",
            Self::Sh | Self::Bash | Self::Auto => ".sh",
        }
    }
}

fn default_true() -> bool {
    true
}

fn default_timeout() -> u16 {
    DEFAULT_TIMEOUT_SECS
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct StartupScript {
    pub id: String,
    pub name: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub shell: ScriptShell,
    #[serde(default)]
    pub content: String,
    #[serde(default)]
    pub working_dir: Option<String>,
    #[serde(default)]
    pub delay_secs: u16,
    #[serde(default = "default_timeout")]
    pub timeout_secs: u16,
}

impl StartupScript {
    pub(crate) fn new_draft(id: String) -> Self {
        Self {
            id,
            name: String::new(),
            enabled: true,
            shell: ScriptShell::Auto,
            content: String::new(),
            working_dir: None,
            delay_secs: 0,
            timeout_secs: DEFAULT_TIMEOUT_SECS,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct StartupScriptsConfig {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub items: Vec<StartupScript>,
}

impl Default for StartupScriptsConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            items: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct ScriptRunResult {
    pub script_id: String,
    pub exit_code: Option<i32>,
    pub timed_out: bool,
    pub duration_ms: u64,
    pub stdout: String,
    pub stderr: String,
    pub error: Option<String>,
    pub ran_at_epoch_ms: u64,
}

pub(crate) fn clamp_script(script: &mut StartupScript) {
    script.delay_secs = script.delay_secs.min(MAX_DELAY_SECS);
    script.timeout_secs = script
        .timeout_secs
        .clamp(MIN_TIMEOUT_SECS, MAX_TIMEOUT_SECS);
    if let Some(dir) = script.working_dir.as_mut() {
        let trimmed = dir.trim().to_owned();
        if trimmed.is_empty() {
            script.working_dir = None;
        } else {
            *dir = trimmed;
        }
    }
}

pub(crate) fn validate_script(script: &StartupScript) -> Result<()> {
    let id = script.id.trim();
    ensure!(!id.is_empty(), "script id cannot be empty");
    ensure!(
        id.chars().count() <= MAX_SCRIPT_ID_CHARS,
        "script id exceeds maximum length ({MAX_SCRIPT_ID_CHARS})"
    );
    ensure!(
        id.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.')),
        "script id may only contain ASCII letters, digits, '-', '_', or '.'"
    );
    let name = script.name.trim();
    ensure!(!name.is_empty(), "script name cannot be empty");
    ensure!(
        name.chars().count() <= MAX_SCRIPT_NAME_CHARS,
        "script name exceeds maximum length ({MAX_SCRIPT_NAME_CHARS})"
    );
    ensure!(
        script.content.len() <= MAX_SCRIPT_CONTENT_BYTES,
        "script content exceeds maximum size ({MAX_SCRIPT_CONTENT_BYTES} bytes)"
    );
    ensure!(
        script.delay_secs <= MAX_DELAY_SECS,
        "script delay_secs must be in 0..={MAX_DELAY_SECS}"
    );
    ensure!(
        (MIN_TIMEOUT_SECS..=MAX_TIMEOUT_SECS).contains(&script.timeout_secs),
        "script timeout_secs must be in {MIN_TIMEOUT_SECS}..={MAX_TIMEOUT_SECS}"
    );
    if let Some(dir) = script.working_dir.as_deref() {
        let trimmed = dir.trim();
        ensure!(
            !trimmed.contains('\0') && trimmed.len() <= 4096,
            "invalid working directory"
        );
    }
    Ok(())
}

pub(crate) fn validate_config(cfg: &StartupScriptsConfig) -> Result<()> {
    ensure!(
        cfg.items.len() <= MAX_SCRIPTS,
        "too many startup scripts (max {MAX_SCRIPTS})"
    );
    let mut seen = std::collections::HashSet::with_capacity(cfg.items.len());
    for script in &cfg.items {
        validate_script(script)?;
        ensure!(
            seen.insert(script.id.as_str()),
            "duplicate startup script id: {}",
            script.id
        );
    }
    Ok(())
}

// --- updates ---

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[cfg_attr(
    any(target_arch = "wasm32", feature = "desktop"),
    derive(serde::Deserialize)
)]
pub(crate) enum Kind {
    Installer,
    Portable,
}

/// The only information the UI or the journal sees when a worker fails.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[cfg_attr(
    any(target_arch = "wasm32", feature = "desktop"),
    derive(serde::Deserialize)
)]
pub(crate) enum Fault {
    Proxy,
    Network,
    /// With the Unix second the limit ends, when GitHub said so.
    RateLimit(Option<u64>),
    Metadata,
    InvalidAsset,
    Storage,
    Elevated,
    Install,
}

impl Fault {
    pub(crate) fn code(self) -> &'static str {
        match self {
            Self::Proxy => "PF5401",
            Self::Network => "PF5402",
            Self::RateLimit(_) => "PF5403",
            Self::Metadata => "PF5404",
            Self::InvalidAsset => "PF5405",
            Self::Storage => "PF5406",
            Self::Elevated => "PF5407",
            Self::Install => "PF5408",
        }
    }

    /// The code with its fixed sentence, for the page and both logs.
    #[cfg(feature = "desktop")]
    pub(crate) fn problem(self) -> crate::problem::Problem {
        use crate::i18n::update as tr;
        let label: fn() -> &'static str = match self {
            Self::Proxy => tr::invalid_proxy,
            Self::Network => tr::network,
            Self::RateLimit(_) => tr::limit,
            Self::Metadata => tr::metadata,
            Self::InvalidAsset => tr::integrity,
            Self::Storage => tr::storage,
            Self::Elevated => tr::elevated,
            Self::Install => tr::launch,
        };
        crate::problem::Problem::new(label, self.code())
    }

    /// The sentence shown and logged, with the local time to retry when known.
    #[cfg(feature = "desktop")]
    pub(crate) fn message(self) -> String {
        if let Self::RateLimit(Some(until)) = self {
            let time = chrono::DateTime::from_timestamp(until as i64, 0);
            if let Some(time) = time {
                let local = time.with_timezone(&chrono::Local).format("%H:%M");
                return crate::i18n::update::limit_until(local);
            }
        }
        self.problem().text().to_owned()
    }

    /// [`Self::code`], with the end of a limit, as the web console sends it.
    #[cfg(all(feature = "console", not(target_arch = "wasm32")))]
    pub(crate) fn wire(self) -> String {
        match self {
            Self::RateLimit(Some(until)) => format!("{}@{until}", self.code()),
            _ => self.code().to_owned(),
        }
    }
}

/// What a running download is doing, for the window to read while it runs.
#[derive(Default)]
pub(crate) struct Transfer {
    pub(crate) received: std::sync::atomic::AtomicU64,
    /// Bytes a second over the last second or so.
    pub(crate) speed: std::sync::atomic::AtomicU64,
    /// Routes left behind for being too slow.
    pub(crate) left: std::sync::atomic::AtomicU32,
    /// The route being tried now.
    pub(crate) route: parking_lot::Mutex<Option<UpdateRoute>>,
}

/// The route that actually served an update check or download.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) enum UpdateRoute {
    Direct,
    Proxy,
    Mirror(String),
}

#[derive(serde::Serialize)]
#[cfg_attr(
    any(target_arch = "wasm32", feature = "desktop"),
    derive(serde::Deserialize)
)]
pub(crate) enum Check {
    Unpublished,
    Current(String),
    Available(Release),
}

#[derive(serde::Serialize)]
#[cfg_attr(
    any(target_arch = "wasm32", feature = "desktop"),
    derive(serde::Deserialize)
)]
pub(crate) struct Release {
    pub(crate) version: String,
    pub(crate) notes: String,
    pub(crate) asset: Option<Asset>,
}

#[derive(Clone, serde::Serialize)]
#[cfg_attr(
    any(target_arch = "wasm32", feature = "desktop"),
    derive(serde::Deserialize)
)]
pub(crate) struct Asset {
    pub(crate) kind: Kind,
    pub(crate) size: u64,
    pub(crate) name: String,
    pub(crate) url: String,
    pub(crate) digest: String,
}

// --- web console ---

/// Compact Base64 codec (RFC 4648 standard alphabet with `=` padding) for
/// binary icon payloads in the web console without extra crate dependencies.
#[cfg(feature = "console")]
pub(crate) mod b64 {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

    pub(crate) fn encode(input: &[u8]) -> String {
        let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
        let (chunks, rem) = input.as_chunks::<3>();
        for chunk in chunks {
            let n = (u32::from(chunk[0]) << 16) | (u32::from(chunk[1]) << 8) | u32::from(chunk[2]);
            out.push(TABLE[((n >> 18) & 0x3f) as usize] as char);
            out.push(TABLE[((n >> 12) & 0x3f) as usize] as char);
            out.push(TABLE[((n >> 6) & 0x3f) as usize] as char);
            out.push(TABLE[(n & 0x3f) as usize] as char);
        }
        if rem.len() == 1 {
            let n = u32::from(rem[0]) << 16;
            out.push(TABLE[((n >> 18) & 0x3f) as usize] as char);
            out.push(TABLE[((n >> 12) & 0x3f) as usize] as char);
            out.push('=');
            out.push('=');
        } else if rem.len() == 2 {
            let n = (u32::from(rem[0]) << 16) | (u32::from(rem[1]) << 8);
            out.push(TABLE[((n >> 18) & 0x3f) as usize] as char);
            out.push(TABLE[((n >> 12) & 0x3f) as usize] as char);
            out.push(TABLE[((n >> 6) & 0x3f) as usize] as char);
            out.push('=');
        }
        out
    }

    // Used by the wasm web console and unit tests.
    #[cfg_attr(not(any(test, target_arch = "wasm32")), allow(dead_code))]
    fn val(byte: u8) -> Option<u32> {
        match byte {
            b'A'..=b'Z' => Some(u32::from(byte - b'A')),
            b'a'..=b'z' => Some(u32::from(byte - b'a' + 26)),
            b'0'..=b'9' => Some(u32::from(byte - b'0' + 52)),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    }

    // Used by the wasm web console and unit tests.
    #[cfg_attr(not(any(test, target_arch = "wasm32")), allow(dead_code))]
    pub(crate) fn decode(input: &str) -> Option<Vec<u8>> {
        let bytes = input.as_bytes();
        if !bytes.len().is_multiple_of(4) {
            return None;
        }
        let mut out = Vec::with_capacity(bytes.len() / 4 * 3);
        let len = bytes.len();
        let (chunks, _) = bytes.as_chunks::<4>();
        for (idx, chunk) in chunks.iter().enumerate() {
            let last = idx * 4 + 4 == len;
            let a = val(chunk[0])?;
            let b = val(chunk[1])?;
            match (chunk[2], chunk[3]) {
                (b'=', b'=') if last => {
                    out.push(((a << 2) | (b >> 4)) as u8);
                }
                (c, b'=') if last => {
                    let c = val(c)?;
                    out.push(((a << 2) | (b >> 4)) as u8);
                    out.push((((b & 0x0f) << 4) | (c >> 2)) as u8);
                }
                (c, d) => {
                    let c = val(c)?;
                    let d = val(d)?;
                    out.push(((a << 2) | (b >> 4)) as u8);
                    out.push((((b & 0x0f) << 4) | (c >> 2)) as u8);
                    out.push((((c & 0x03) << 6) | d) as u8);
                }
            }
        }
        Some(out)
    }
}

/// Serializable rule-data modification times (Unix epoch milliseconds).
#[cfg(all(feature = "console", not(target_arch = "wasm32")))]
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub(crate) struct RuleDataStatusWire {
    pub geosite_ms: Option<u64>,
    pub geoip_ms: Option<u64>,
    pub lists_ms: HashMap<String, u64>,
}

/// DNS counter snapshot mirrored with each poll to avoid render-time RPCs.
#[cfg(feature = "console")]
#[derive(Debug, Clone, Copy, Default, serde::Serialize)]
#[cfg_attr(
    any(target_arch = "wasm32", feature = "desktop"),
    derive(serde::Deserialize)
)]
pub(crate) struct DnsStatsWire {
    pub queries: u64,
    pub fake_answers: u64,
    pub forwarded: u64,
    pub upstream_errors: u64,
    pub fail_closed: u64,
    pub pool_mappings: usize,
    pub pool_capacity: usize,
}

/// Optional options object passed as the third argument to `mirror`.
#[cfg(feature = "console")]
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(crate) struct MirrorOptions {
    /// Maximum recent connections to send (defaults to `CONNECTIONS_SENT`).
    pub connections: Option<usize>,
    /// `(since_seq, known_clears, known_used)` for incremental log deltas.
    pub logs_since: Option<(u64, u64, usize)>,
    /// Whether to include `host` even if nothing changed (defaults to `true`).
    pub want_host: Option<bool>,
    /// Whether to attach the one-shot startup bootstrap bundle.
    pub want_startup: Option<bool>,
}

/// One-shot startup state sent with the initial `mirror` call so the web page
/// boots in a single HTTP round-trip instead of a serial waterfall.
#[cfg(feature = "console")]
#[derive(serde::Serialize)]
#[cfg_attr(
    any(target_arch = "wasm32", feature = "desktop"),
    derive(serde::Deserialize)
)]
pub(crate) struct StartupMirror {
    pub engines: Vec<proxyfilter_engine::EngineDescriptor>,
    pub host_compat: proxyfilter_engine::HostCompat,
    pub ui_prefs: Option<String>,
    pub profile_order: Option<String>,
    pub autostart: bool,
    pub service_status: String,
    pub profiles: Vec<proxyfilter_core::ProfileInfo>,
}

/// Facts about the computer the program runs on.
#[cfg(feature = "console")]
#[derive(Debug, Clone, Default, serde::Serialize)]
#[cfg_attr(
    any(target_arch = "wasm32", feature = "desktop"),
    derive(serde::Deserialize)
)]
pub(crate) struct HostFacts {
    /// `windows`, `linux` or `macos`.
    pub os: String,
    pub elevated: bool,
    pub memory_trim: bool,
    /// Windows 11's optically sized interface font is installed.
    pub variable_font: bool,
    /// The system language tag, as the window reads it.
    pub locale: Option<String>,
    pub tray: bool,
    /// The system accent colour, `[light mode, dark mode]` as `0xRRGGBB`.
    #[serde(default)]
    pub accent: Option<[u32; 2]>,
    pub exe: String,
    pub data_dir: std::path::PathBuf,
    pub default_data_dir: std::path::PathBuf,
    /// Whether this server build hosts an in-process desktop window (which owns Wi-Fi ticks).
    #[serde(default)]
    pub has_desktop_window: bool,
    /// Manual service commands cached with host facts to avoid render-time RPCs.
    #[serde(default)]
    pub manual_install_command: Option<String>,
    #[serde(default)]
    pub manual_uninstall_command: Option<String>,
}

/// Status of a real UDP relay & NAT mapping check for one proxy node.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum UdpProbeState {
    Running,
    Done(proxyfilter_engine::UdpProbeOutcome),
}

/// Everything the window reads while it draws, sent to the page in one piece.
#[cfg(feature = "console")]
#[derive(serde::Serialize)]
#[cfg_attr(
    any(target_arch = "wasm32", feature = "desktop"),
    derive(serde::Deserialize)
)]
pub(crate) struct Mirror {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host: Option<HostFacts>,
    pub revision: u64,
    /// The profile as JSON, left out while the page already has this revision.
    pub config: Option<String>,
    pub encrypted: bool,
    pub preferences: proxyfilter_core::Preferences,
    pub engine_status: proxyfilter_engine::EngineStatus,
    pub display_status: proxyfilter_engine::EngineStatus,
    pub command_state: CommandState,
    pub main_address: String,
    pub main_listener_running: bool,
    pub active_profile: Option<String>,
    pub system_port: Option<String>,
    pub system_proxy_applied: bool,
    pub running_ports: usize,
    pub port_stats: HashMap<String, PortStats>,
    #[serde(default)]
    pub forward_stats: HashMap<String, PortStats>,
    pub strict: StrictStatus,
    pub recovery_notice: bool,
    pub diagnostic: Option<String>,
    pub journal_available: bool,
    pub telemetry: proxyfilter_core::TelemetrySnapshot,
    /// Omitted when the page already holds the same log buffer version.
    pub logs: Option<proxyfilter_core::MemoryLogSnapshot>,
    /// Incremental log entries when `logs_since` can be advanced without a full reset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub log_delta: Option<proxyfilter_core::MemoryLogDelta>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dns_stats: Option<DnsStatsWire>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub startup: Option<StartupMirror>,
    pub hits: HashMap<String, u64>,
    pub default_hits: u64,
    pub loop_diagnostics: proxyfilter_engine::loop_guard::LoopDiagnostics,
    pub probe_running: bool,
    pub probe_status: HashMap<String, String>,
    #[serde(default)]
    pub udp_probe: HashMap<String, UdpProbeState>,
    pub node_server_ips: HashMap<String, (Option<Ipv4Addr>, Option<Ipv6Addr>)>,
    pub node_ip_problems: std::collections::HashMap<String, crate::problem::Problem>,
    pub node_ips: HashMap<String, NodeIps>,
    pub own_ips: OwnIps,
    pub ip_lookup: LookupState,
    pub places: HashMap<IpAddr, Place>,
    pub exit_check: Option<ExitCheck>,
    pub web_settings: crate::web::settings::WebSettings,
    pub web_status: crate::web::WebStatus,
}
/// Connections sent with each look, as many as the window reads.
#[cfg(feature = "console")]
pub(crate) const CONNECTIONS_SENT: usize = 1000;

pub(crate) const PASSPHRASE_FILE_ENV: &str = "PROXYFILTER_PASSPHRASE_FILE";

/// Build the localized one-click Agent prompt for `locale` embedding `exe`.
pub(crate) fn agent_prompt_for(locale: crate::i18n::Locale, exe: &str) -> String {
    let template = crate::i18n::lookup_in(locale, "cli.agent_prompt");
    crate::i18n::render(
        template,
        &[
            ("exe", &exe),
            ("guide", &"agent-readme.md"),
            ("env", &PASSPHRASE_FILE_ENV),
        ],
    )
}

#[cfg(all(test, feature = "console"))]
mod b64_tests {
    use super::b64;

    #[test]
    fn base64_round_trips_all_padding_shapes() {
        for sample in [
            b"".as_slice(),
            b"f",
            b"fo",
            b"foo",
            b"foob",
            b"fooba",
            b"foobar",
            &[0, 1, 2, 250, 254, 255],
        ] {
            let encoded = b64::encode(sample);
            assert_eq!(b64::decode(&encoded).as_deref(), Some(sample));
        }
        assert!(b64::decode("abc").is_none());
        assert!(b64::decode("****").is_none());
    }
}
