//! Unix system-proxy logic with an injectable command runner.
//!
//! The platform entry points in `system_proxy.rs` pass a real command runner;
//! tests pass a memory-backed runner so the same parsing, verification and
//! rollback logic runs without touching the host's network settings.

use super::{split_host_port, SystemProxyStatus, SystemProxyTarget};
#[cfg(any(target_os = "linux", test))]
use anyhow::bail;
use anyhow::{ensure, Context, Result};
use std::collections::BTreeSet;
use std::net::Ipv6Addr;

/// Result of one simulated or real external command.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct CommandOutput {
    pub success: bool,
    pub stdout: String,
    pub stderr: String,
}

#[cfg(test)]
impl CommandOutput {
    fn ok(stdout: impl Into<String>) -> Self {
        Self {
            success: true,
            stdout: stdout.into(),
            stderr: String::new(),
        }
    }

    fn failed(stderr: impl Into<String>) -> Self {
        Self {
            success: false,
            stdout: String::new(),
            stderr: stderr.into(),
        }
    }
}

/// Everything the Unix backends need from the operating system.
pub(crate) trait CommandRunner {
    fn run(&self, program: &str, args: &[String]) -> Result<CommandOutput>;
    #[cfg(target_os = "linux")]
    fn find(&self, names: &[&str]) -> Option<String>;
}

/// Production runner. No command is spawned until a backend calls `run`.
pub(crate) struct RealRunner;

impl CommandRunner for RealRunner {
    fn run(&self, program: &str, args: &[String]) -> Result<CommandOutput> {
        let out = crate::unix_command::system_tool(program, args, &[])?;
        Ok(CommandOutput {
            success: out.status.success(),
            stdout: String::from_utf8(out.stdout).context("系统代理返回了无效文本")?,
            stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
        })
    }

    #[cfg(target_os = "linux")]
    fn find(&self, names: &[&str]) -> Option<String> {
        names
            .iter()
            .find(|name| crate::os_compat::find_in_path(name).is_some())
            .map(|name| (*name).to_owned())
    }
}

fn invoke<R: CommandRunner>(runner: &R, program: &str, args: &[&str]) -> Result<CommandOutput> {
    let owned: Vec<String> = args.iter().map(|arg| (*arg).to_owned()).collect();
    runner
        .run(program, &owned)
        .with_context(|| format!("执行 {program} {:?} 失败", args))
}

#[cfg(any(target_os = "macos", test))]
fn trim_lines(raw: &str) -> impl Iterator<Item = &str> {
    raw.lines().map(str::trim).filter(|line| !line.is_empty())
}

fn push_unique(list: &mut Vec<String>, value: String) {
    if !value.is_empty() && !list.contains(&value) {
        list.push(value);
    }
}

/// Windows-style bypass list as plain hosts and CIDRs understood by Linux.
#[cfg(target_os = "linux")]
pub(crate) fn bypass_hosts(bypass: &str) -> Vec<String> {
    let mut hosts = Vec::new();
    for item in bypass.split([';', ',']).map(str::trim) {
        match item {
            "" | "<local>" => {}
            "172.2?.*" => {
                for n in 20..=29 {
                    push_unique(&mut hosts, format!("172.{n}.0.0/16"));
                }
            }
            _ => {
                let item = item.trim_start_matches('[').trim_end_matches(']');
                let host = wildcard_to_cidr(item).unwrap_or_else(|| item.to_owned());
                push_unique(&mut hosts, host);
            }
        }
    }
    hosts
}

/// Normalized GNOME `ignore-hosts` items with GVariant-breaking `'` and `\` stripped.
#[cfg(target_os = "linux")]
pub(crate) fn gnome_ignore_host_entries(bypass: &str) -> Vec<String> {
    let mut cleaned = Vec::new();
    for host in bypass_hosts(bypass) {
        let sanitized = host.replace(['\\', '\''], "");
        push_unique(&mut cleaned, sanitized);
    }
    cleaned
}

/// A GVariant string list for GNOME `ignore-hosts`.
#[cfg(target_os = "linux")]
pub(crate) fn gnome_ignore_hosts(bypass: &str) -> String {
    let quoted: Vec<String> = gnome_ignore_host_entries(bypass)
        .iter()
        .map(|host| format!("'{host}'"))
        .collect();
    format!("[{}]", quoted.join(", "))
}

/// Whether `current` is a valid intermediate or final KDE state while
/// transitioning from `base` to `target` (for write-ahead crash recovery).
#[cfg(target_os = "linux")]
pub(crate) fn kde_matches_pending(
    base: &kde::KdeProxySnapshot,
    target: &SystemProxyTarget,
    current: &kde::KdeProxySnapshot,
) -> bool {
    let SystemProxyTarget::Manual { server, bypass } = target;
    let Ok((host, port)) = split_host_port(server) else {
        return false;
    };
    let http = kde::proxy_url("http", &host, port);
    let socks = kde::proxy_url("socks", &host, port);
    let no_proxy = bypass_hosts(bypass).join(",");
    let desired: [(&str, Option<&str>); 7] = [
        ("ProxyType", Some("1")),
        ("httpProxy", Some(http.as_str())),
        ("httpsProxy", Some(http.as_str())),
        ("socksProxy", Some(socks.as_str())),
        ("NoProxyFor", Some(no_proxy.as_str())),
        ("ReversedException", Some("false")),
        ("Proxy Config Script", Some("")),
    ];
    fn lookup<'a>(snap: &'a kde::KdeProxySnapshot, key: &str) -> Option<&'a str> {
        snap.values
            .iter()
            .find(|(k, _)| k == key)
            .and_then(|(_, v)| v.as_deref())
    }
    for (key, expected) in desired {
        let cur_val = lookup(current, key);
        let base_val = lookup(base, key);
        if cur_val != base_val && cur_val != expected {
            return false;
        }
    }
    true
}

/// macOS bypass domains keep wildcards (`127.*`) instead of Linux CIDRs.
#[cfg(any(target_os = "macos", test))]
fn macos_bypass_domains(bypass: &str) -> Vec<String> {
    let mut domains = Vec::new();
    for item in bypass.split([';', ',']).map(str::trim) {
        match item {
            "" | "<local>" => {}
            "172.2?.*" => {
                for n in 20..=29 {
                    push_unique(&mut domains, format!("172.{n}.*"));
                }
            }
            _ => {
                let item = item.trim_start_matches('[').trim_end_matches(']');
                if !item.eq_ignore_ascii_case("Empty") {
                    push_unique(&mut domains, item.to_owned());
                }
            }
        }
    }
    domains
}

/// `10.*` becomes `10.0.0.0/8`; `192.168.*` becomes `192.168.0.0/16`.
#[cfg(target_os = "linux")]
fn wildcard_to_cidr(item: &str) -> Option<String> {
    let prefix = item.strip_suffix(".*")?;
    let octets: Vec<u8> = prefix
        .split('.')
        .map(str::parse)
        .collect::<std::result::Result<_, _>>()
        .ok()?;
    if octets.is_empty() || octets.len() > 3 {
        return None;
    }
    let mut full = octets.clone();
    full.resize(4, 0);
    Some(format!(
        "{}.{}.{}.{}/{}",
        full[0],
        full[1],
        full[2],
        full[3],
        octets.len() * 8
    ))
}

#[cfg(target_os = "linux")]
fn gvariant_string(value: &str) -> String {
    format!("'{}'", value.replace('\\', "\\\\").replace('\'', "\\'"))
}

#[cfg(target_os = "linux")]
fn unescape_gvariant(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut chars = value.chars();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            match chars.next() {
                Some('\\') => out.push('\\'),
                Some('\'') => out.push('\''),
                Some('"') => out.push('"'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => out.push('\\'),
            }
        } else {
            out.push(ch);
        }
    }
    out
}

#[cfg(target_os = "linux")]
fn parse_gvariant_string(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    match trimmed
        .strip_prefix('\'')
        .and_then(|value| value.strip_suffix('\''))
        .or_else(|| trimmed.strip_prefix('"')?.strip_suffix('"'))
    {
        Some(value) => Some(unescape_gvariant(value)),
        None if trimmed == "[]" => None,
        None => Some(unescape_gvariant(trimmed)),
    }
}

#[cfg(target_os = "linux")]
fn parse_gvariant_list(raw: &str) -> Vec<String> {
    let trimmed = raw.trim();
    let trimmed = trimmed.strip_prefix("@as ").unwrap_or(trimmed).trim();
    let inner = trimmed
        .strip_prefix('[')
        .and_then(|value| value.strip_suffix(']'))
        .unwrap_or(trimmed);
    if inner.trim().is_empty() {
        return Vec::new();
    }
    let mut items = Vec::new();
    let mut start = 0usize;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for (idx, ch) in inner.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match quote {
            Some(_) if ch == '\\' => escaped = true,
            Some(q) if ch == q => quote = None,
            Some(_) => {}
            None if ch == '\'' || ch == '"' => quote = Some(ch),
            None if ch == ',' => {
                if let Some(item) = parse_gvariant_string(&inner[start..idx]) {
                    items.push(item);
                }
                start = idx + 1;
            }
            None => {}
        }
    }
    if let Some(item) = parse_gvariant_string(&inner[start..]) {
        items.push(item);
    }
    items
}

fn format_server(host: &str, port: u16) -> String {
    if host.contains(':') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    }
}

#[cfg(target_os = "linux")]
fn format_server_str(host: &str, port: &str) -> String {
    match port.trim().parse::<u16>() {
        Ok(port) => format_server(host, port),
        Err(_) => format!("{host}:{port}"),
    }
}

fn host_equal(left: &str, right: &str) -> bool {
    match (
        left.trim().parse::<Ipv6Addr>(),
        right.trim().parse::<Ipv6Addr>(),
    ) {
        (Ok(left), Ok(right)) => left == right,
        _ => left.trim().eq_ignore_ascii_case(right.trim()),
    }
}

fn port_equal(left: &str, right: &str) -> bool {
    match (left.trim().parse::<u16>(), right.trim().parse::<u16>()) {
        (Ok(left), Ok(right)) => left == right,
        _ => left.trim() == right.trim(),
    }
}

fn same_values<T: Ord + Eq>(
    left: impl IntoIterator<Item = T>,
    right: impl IntoIterator<Item = T>,
) -> bool {
    left.into_iter().collect::<BTreeSet<_>>() == right.into_iter().collect::<BTreeSet<_>>()
}

#[cfg(target_os = "linux")]
#[path = "gnome.rs"]
pub mod gnome;
#[cfg(target_os = "linux")]
#[path = "kde.rs"]
pub mod kde;
#[cfg(target_os = "linux")]
#[path = "linux.rs"]
pub mod linux;
/// macOS `networksetup` back end.
#[cfg(any(target_os = "macos", test))]
#[path = "macos.rs"]
pub mod macos;

#[cfg(all(test, target_os = "linux"))]
#[path = "unix_tests.rs"]
mod tests;
