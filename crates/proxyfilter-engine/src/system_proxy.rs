//! Cross-platform opt-in OS manual system proxy manager with snapshot/restore
//! semantics and RAII rollback on Drop.
//!
//! Supported platforms:
//! - Windows 7–11: `HKCU\Software\Microsoft\Windows\CurrentVersion\Internet Settings`
//!   + `WinINet::InternetSetOptionW(INTERNET_OPTION_SETTINGS_CHANGED / REFRESH)`.
//! - macOS 12–15: `networksetup` per active network service.
//! - Linux GNOME (and other GTK desktops): `gsettings org.gnome.system.proxy`.
//! - Linux KDE Plasma 5/6: `kioslaverc` `[Proxy Settings]` through
//!   `kwriteconfig6`/`kwriteconfig5`, then KIO is told to reload.

use anyhow::{ensure, Context, Result};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};

/// Default loopback/private bypass list for Windows WinINet.
pub const DEFAULT_WINDOWS_BYPASS: &str =
    "<local>;localhost;127.*;10.*;172.16.*;172.17.*;172.18.*;172.19.*;172.2?.*;172.30.*;172.31.*;192.168.*;[::1]";

/// Desired OS system proxy target (Clash-style direct manual proxy, strictly opt-in).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum SystemProxyTarget {
    /// Manual HTTP/SOCKS server (e.g. `127.0.0.1:17890`) plus bypass list.
    Manual { server: String, bypass: String },
}

/// Live OS proxy configuration observed from the system.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SystemProxyStatus {
    pub enabled: bool,
    pub server: Option<String>,
    pub bypass: Option<String>,
    pub pac_url: Option<String>,
    pub platform_note: String,
}

/// Exact pre-activation OS proxy state captured so `restore()` leaves zero residue.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SystemProxySnapshot {
    pub enabled: bool,
    pub server: Option<String>,
    pub bypass: Option<String>,
    pub pac_url: Option<String>,
    #[cfg(target_os = "macos")]
    pub macos_services: Vec<unix::macos::ServiceProxySnapshot>,
    #[cfg(target_os = "linux")]
    pub linux_gnome: Option<unix::gnome::GnomeProxySnapshot>,
    #[cfg(target_os = "linux")]
    pub linux_kde: Option<unix::kde::KdeProxySnapshot>,
}

/// Validate a target before writing anything to the OS registry/configuration.
pub fn validate_target(target: &SystemProxyTarget) -> Result<()> {
    match target {
        SystemProxyTarget::Manual { server, bypass } => {
            let trimmed = server.trim();
            ensure!(!trimmed.is_empty(), "系统代理服务器地址不能为空");
            ensure!(
                !trimmed.chars().any(|c| c.is_control() || c.is_whitespace()),
                "系统代理服务器地址包含非法空白或控制字符"
            );
            let (host, _) = split_host_port(trimmed)?;
            ensure!(
                host.eq_ignore_ascii_case("localhost")
                    || host
                        .parse::<std::net::IpAddr>()
                        .is_ok_and(|ip| ip.is_loopback()),
                "系统代理只能指向回环地址"
            );
            ensure!(
                !bypass.chars().any(|c| c.is_control()),
                "系统代理绕过列表包含非法控制字符"
            );
            Ok(())
        }
    }
}

/// Parse a `host:port` (including bracketed IPv6 `[::1]:17890`) into `(host, port)`.
pub fn split_host_port(server: &str) -> Result<(String, u16)> {
    let trimmed = server.trim();
    if let Some(rest) = trimmed.strip_prefix('[') {
        let (host, tail) = rest.split_once(']').context("无效的 IPv6 代理地址")?;
        ensure!(host.parse::<std::net::Ipv6Addr>().is_ok(), "IPv6 地址无效");
        ensure!(!tail.contains(']'), "IPv6 代理地址有多余的右括号");
        let port_str = tail.strip_prefix(':').context("缺少端口号")?;
        let port: u16 = port_str.parse().context("端口号无效")?;
        ensure!(port != 0, "端口号不能为 0");
        Ok((host.to_owned(), port))
    } else {
        let (host, port_str) = trimmed.rsplit_once(':').context("缺少端口号")?;
        ensure!(
            !host.is_empty() && !host.contains([':', '[', ']']),
            "主机名或 IPv6 地址格式无效"
        );
        let port: u16 = port_str.parse().context("端口号无效")?;
        ensure!(port != 0, "端口号不能为 0");
        Ok((host.to_owned(), port))
    }
}

mod journal;
mod ownership;
pub use journal::Recovery as SystemProxyRecovery;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod unix;
use std::sync::atomic::{AtomicBool, Ordering};

/// Opt-in OS proxy. Only restore an override while we still own it.
pub struct SystemProxyManager {
    state: Mutex<ownership::Ownership>,
    // Window rendering must never wait for a platform command.
    held: AtomicBool,
    /// Backup on disk so a killed run is undone by the next start.
    journal: Option<std::path::PathBuf>,
    on_hold: Option<HoldHook>,
}

/// Called with whether our proxy is currently written to the system.
type HoldHook = Box<dyn Fn(bool) + Send + Sync>;

impl Default for SystemProxyManager {
    fn default() -> Self {
        Self::new()
    }
}

impl SystemProxyManager {
    pub fn new() -> Self {
        Self {
            state: Mutex::default(),
            held: AtomicBool::new(false),
            journal: None,
            on_hold: None,
        }
    }

    /// Keep the backup in `path` as well, for [`Self::recover_leftover`].
    pub fn with_journal(path: std::path::PathBuf) -> Self {
        Self {
            state: Mutex::default(),
            held: AtomicBool::new(false),
            journal: Some(path),
            on_hold: None,
        }
    }

    /// Tell `hook` after every change whether our proxy is written to the
    /// system, for whatever has to outlive this process.
    pub fn on_hold_change(mut self, hook: impl Fn(bool) + Send + Sync + 'static) -> Self {
        self.on_hold = Some(Box::new(hook));
        self
    }

    /// Put back the system proxy a previous run set and never restored,
    /// unless someone has changed it since. Call before applying a new one.
    pub fn recover_leftover(&self) -> Result<SystemProxyRecovery> {
        let Some(path) = self.journal.as_deref() else {
            return Ok(SystemProxyRecovery::Nothing);
        };
        let _guard = self.state.lock();
        let outcome = journal::recover(path, platform_capture_for_snapshot, platform_restore);
        if let (false, Some(hook)) = (path.exists(), &self.on_hold) {
            hook(false);
        }
        outcome
    }

    fn persist(&self, owner: &ownership::Ownership) {
        if let Some(path) = &self.journal {
            journal::save(path, owner);
        }
        if let Some(hook) = &self.on_hold {
            hook(owner.record().is_some());
        }
    }

    pub fn default_bypass() -> &'static str {
        DEFAULT_WINDOWS_BYPASS
    }

    pub fn is_applied(&self) -> bool {
        self.held.load(Ordering::Acquire)
    }

    /// Read live system proxy state from the host OS without modifying anything.
    pub fn read_status() -> Result<SystemProxyStatus> {
        platform_read_status()
    }

    /// Apply a manual proxy server to the host OS, saving a one-time backup snapshot first.
    pub fn apply(&self, target: SystemProxyTarget) -> Result<()> {
        validate_target(&target)?;
        let mut guard = self.state.lock();
        let result = guard.apply_with_wal(
            platform_capture_snapshot,
            |wal_original, wal_written| {
                if let Some(path) = &self.journal {
                    journal::save_pending(path, wal_original, wal_written, &target);
                }
                if let Some(hook) = &self.on_hold {
                    hook(true);
                }
            },
            |before| platform_apply(&target, before),
            platform_restore,
        );
        self.held.store(guard.held(), Ordering::Release);
        self.persist(&guard);
        result
    }

    /// A failed restore retains the first backup. Never force a write on unknown state.
    pub fn restore(&self) -> Result<()> {
        let mut guard = self.state.lock();
        let result = guard.restore(platform_capture_snapshot, platform_restore);
        self.held.store(guard.held(), Ordering::Release);
        self.persist(&guard);
        result
    }
}

impl Drop for SystemProxyManager {
    fn drop(&mut self) {
        if self.is_applied() {
            let _ = self.restore();
        }
    }
}

#[cfg(windows)]
mod win;

#[cfg(target_os = "linux")]
fn desktop() -> (Option<String>, Option<String>) {
    (
        std::env::var("XDG_CURRENT_DESKTOP").ok(),
        std::env::var("KDE_FULL_SESSION").ok(),
    )
}

fn platform_read_status() -> Result<SystemProxyStatus> {
    #[cfg(windows)]
    {
        win::read_status()
    }
    #[cfg(target_os = "macos")]
    {
        unix::macos::read_status(&unix::RealRunner)
    }
    #[cfg(target_os = "linux")]
    {
        let (desktop, session) = desktop();
        unix::linux::read_status(&unix::RealRunner, desktop.as_deref(), session.as_deref())
    }
    #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
    {
        anyhow::bail!("当前平台不支持系统代理读取")
    }
}

#[cfg(target_os = "linux")]
fn linux_capture_for_reference<R: unix::CommandRunner>(
    runner: &R,
    reference: &SystemProxySnapshot,
    desktop: Option<&str>,
    session: Option<&str>,
) -> Result<SystemProxySnapshot> {
    let want_kde = reference.linux_kde.is_some();
    let want_gnome = reference.linux_gnome.is_some();
    if want_kde || want_gnome {
        let mut snap = SystemProxySnapshot::default();
        if want_kde {
            snap.linux_kde = Some(unix::kde::capture(runner)?);
        }
        if want_gnome {
            snap.linux_gnome = Some(unix::gnome::capture(runner)?);
        }
        return Ok(snap);
    }
    if unix::linux::is_kde(desktop, session) {
        Ok(SystemProxySnapshot {
            linux_kde: Some(unix::kde::capture(runner)?),
            ..Default::default()
        })
    } else {
        Ok(SystemProxySnapshot {
            linux_gnome: Some(unix::gnome::capture(runner)?),
            ..Default::default()
        })
    }
}

/// Capture live proxy state using the same Linux backend(s) recorded in `reference`
/// so recovery succeeds even from a daemon or terminal without desktop env vars.
fn platform_capture_for_snapshot(reference: &SystemProxySnapshot) -> Result<SystemProxySnapshot> {
    #[cfg(target_os = "linux")]
    {
        let (desktop, session) = desktop();
        linux_capture_for_reference(
            &unix::RealRunner,
            reference,
            desktop.as_deref(),
            session.as_deref(),
        )
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = reference;
        platform_capture_snapshot()
    }
}

fn platform_capture_snapshot() -> Result<SystemProxySnapshot> {
    #[cfg(windows)]
    {
        win::capture_snapshot()
    }
    #[cfg(target_os = "macos")]
    {
        Ok(SystemProxySnapshot {
            macos_services: unix::macos::capture(&unix::RealRunner)?,
            ..Default::default()
        })
    }
    #[cfg(target_os = "linux")]
    {
        let (desktop, session) = desktop();
        if unix::linux::is_kde(desktop.as_deref(), session.as_deref()) {
            Ok(SystemProxySnapshot {
                linux_kde: Some(unix::kde::capture(&unix::RealRunner)?),
                ..Default::default()
            })
        } else {
            Ok(SystemProxySnapshot {
                linux_gnome: Some(unix::gnome::capture(&unix::RealRunner)?),
                ..Default::default()
            })
        }
    }
    #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
    {
        anyhow::bail!("当前平台不支持系统代理备份")
    }
}

fn platform_apply(
    target: &SystemProxyTarget,
    before: &SystemProxySnapshot,
) -> Result<SystemProxySnapshot> {
    #[cfg(windows)]
    {
        let _ = before;
        win::apply(target)?;
        let after = win::capture_snapshot()?;
        let SystemProxyTarget::Manual { server, bypass } = target;
        ensure!(
            after.enabled
                && after.server.as_deref() == Some(server.trim())
                && after.bypass.as_deref().unwrap_or_default() == bypass.trim()
                && after.pac_url.is_none(),
            "系统代理写入后校验失败"
        );
        Ok(after)
    }
    #[cfg(target_os = "macos")]
    {
        Ok(SystemProxySnapshot {
            macos_services: unix::macos::apply(&unix::RealRunner, target, &before.macos_services)?,
            ..Default::default()
        })
    }
    #[cfg(target_os = "linux")]
    {
        let (desktop, session) = desktop();
        unix::linux::apply(
            &unix::RealRunner,
            target,
            before.linux_gnome.as_ref(),
            before.linux_kde.as_ref(),
            desktop.as_deref(),
            session.as_deref(),
        )
    }
    #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
    {
        let _ = (target, before);
        anyhow::bail!("当前平台不支持写入系统代理")
    }
}

fn platform_restore(snapshot: &SystemProxySnapshot) -> Result<()> {
    #[cfg(windows)]
    {
        win::restore(snapshot)
    }
    #[cfg(target_os = "macos")]
    {
        unix::macos::restore(&unix::RealRunner, &snapshot.macos_services)
    }
    #[cfg(target_os = "linux")]
    {
        unix::linux::restore(
            &unix::RealRunner,
            snapshot.linux_gnome.as_ref(),
            snapshot.linux_kde.as_ref(),
        )
    }
    #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
    {
        let _ = snapshot;
        anyhow::bail!("当前平台不支持恢复系统代理")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_manual_targets_strictly() {
        assert!(validate_target(&SystemProxyTarget::Manual {
            server: "127.0.0.1:17890".into(),
            bypass: DEFAULT_WINDOWS_BYPASS.into(),
        })
        .is_ok());
        assert!(validate_target(&SystemProxyTarget::Manual {
            server: "[::1]:17890".into(),
            bypass: "<local>".into(),
        })
        .is_ok());

        for server in [
            "192.0.2.1:8080",
            "[2001:db8::1]:80",
            "::1:80",
            "127.0.0.1:0",
            "0.0.0.0:90",
        ] {
            assert!(
                validate_target(&SystemProxyTarget::Manual {
                    server: server.to_owned(),
                    bypass: String::new(),
                })
                .is_err(),
                "{server}"
            );
        }
        for bad in [
            SystemProxyTarget::Manual {
                server: "".into(),
                bypass: String::new(),
            },
            SystemProxyTarget::Manual {
                server: "127.0.0.1".into(),
                bypass: String::new(),
            },
            SystemProxyTarget::Manual {
                server: "127.0.0.1:8080\r\nInjected".into(),
                bypass: String::new(),
            },
        ] {
            assert!(validate_target(&bad).is_err(), "should reject {bad:?}");
        }
    }

    #[test]
    fn parses_ipv4_and_ipv6_host_ports() {
        assert_eq!(
            split_host_port("127.0.0.1:17890").unwrap(),
            ("127.0.0.1".into(), 17890)
        );
        assert_eq!(split_host_port("[::1]:7890").unwrap(), ("::1".into(), 7890));
        assert!(split_host_port("127.0.0.1:0").is_err());
        assert!(split_host_port("[::1]").is_err());
        assert!(split_host_port("[gg::1]:7890").is_err());
        assert!(split_host_port("[::1]]:7890").is_err());
    }

    #[test]
    fn read_only_status_probe_succeeds_without_mutating_host() {
        let mgr = SystemProxyManager::new();
        assert!(!mgr.is_applied());
        assert!(mgr.restore().is_ok());
        #[cfg(windows)]
        {
            let status = SystemProxyManager::read_status().unwrap();
            assert!(status.platform_note.contains("WinINet"));
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn gnome_ignore_hosts_converts_windows_bypass_list() {
        let list = super::unix::gnome_ignore_hosts(DEFAULT_WINDOWS_BYPASS);
        assert!(list.starts_with("['localhost', '127.0.0.0/8', '10.0.0.0/8', '172.16.0.0/16'"));
        assert!(list.contains("'172.25.0.0/16'"));
        assert!(list.contains("'192.168.0.0/16'"));
        assert!(list.ends_with("'::1']"));
        assert!(!list.contains("<local>"));
        assert_eq!(
            super::unix::gnome_ignore_hosts("*.corp.example;'x"),
            "['*.corp.example', 'x']"
        );
        // Write-side sanitization and readback verification must agree on quotes/backslashes.
        let target = SystemProxyTarget::Manual {
            server: "127.0.0.1:17890".into(),
            bypass: "*.corp.example;'x;a\\b;'".into(),
        };
        let written = super::unix::gnome::GnomeProxySnapshot {
            mode: "manual".into(),
            http_host: "127.0.0.1".into(),
            http_port: "17890".into(),
            https_host: "127.0.0.1".into(),
            https_port: "17890".into(),
            socks_host: "127.0.0.1".into(),
            socks_port: "17890".into(),
            autoconfig_url: String::new(),
            ignore_hosts: super::unix::gnome_ignore_hosts("*.corp.example;'x;a\\b;'"),
        };
        assert!(super::unix::gnome::snapshot_matches_target(
            &target, &written
        ));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_recovery_capture_follows_journal_backend_without_desktop_env() {
        struct BackendProbe;
        impl super::unix::CommandRunner for BackendProbe {
            fn run(&self, program: &str, args: &[String]) -> Result<super::unix::CommandOutput> {
                if program == "kreadconfig6" {
                    let key = args
                        .iter()
                        .position(|a| a == "--key")
                        .and_then(|i| args.get(i + 1))
                        .map(String::as_str)
                        .unwrap_or("");
                    let val = if key == "ProxyType" { "0" } else { "" };
                    return Ok(super::unix::CommandOutput {
                        success: true,
                        stdout: format!("{val}\n"),
                        stderr: String::new(),
                    });
                }
                if program == "gsettings" {
                    let val = match args.get(2).map(String::as_str) {
                        Some("ignore-hosts") => "[]",
                        Some("port") => "8080",
                        Some("mode") => "'none'",
                        _ => "''",
                    };
                    return Ok(super::unix::CommandOutput {
                        success: true,
                        stdout: format!("{val}\n"),
                        stderr: String::new(),
                    });
                }
                anyhow::bail!("unexpected {program}")
            }

            fn find(&self, names: &[&str]) -> Option<String> {
                names
                    .iter()
                    .find(|n| **n == "kreadconfig6" || **n == "kwriteconfig6")
                    .map(|n| (*n).to_owned())
            }
        }

        let kde_ref = SystemProxySnapshot {
            linux_kde: Some(super::unix::kde::KdeProxySnapshot::default()),
            ..Default::default()
        };
        // Even with XDG_CURRENT_DESKTOP/KDE_FULL_SESSION unset, KDE journal captures KDE.
        let captured = linux_capture_for_reference(&BackendProbe, &kde_ref, None, None).unwrap();
        assert!(captured.linux_kde.is_some());
        assert!(captured.linux_gnome.is_none());

        let gnome_ref = SystemProxySnapshot {
            linux_gnome: Some(super::unix::gnome::GnomeProxySnapshot::default()),
            ..Default::default()
        };
        // Even under KDE env vars, a GNOME journal captures GNOME.
        let captured =
            linux_capture_for_reference(&BackendProbe, &gnome_ref, Some("KDE"), Some("true"))
                .unwrap();
        assert!(captured.linux_gnome.is_some());
        assert!(captured.linux_kde.is_none());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn kde_session_is_detected_from_the_environment() {
        use super::unix::linux::is_kde;
        assert!(is_kde(Some("KDE"), None));
        assert!(is_kde(Some("ubuntu:KDE"), None));
        assert!(is_kde(None, Some("true")));
        assert!(!is_kde(Some("GNOME"), None));
        assert!(!is_kde(Some("ubuntu:GNOME"), Some("")));
        assert!(!is_kde(None, None));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn kde_proxy_values_use_kde_format_and_read_back() {
        use super::unix::kde::{parse_proxy_url, proxy_url};
        assert_eq!(
            proxy_url("http", "127.0.0.1", 17890),
            "http://127.0.0.1 17890"
        );
        assert_eq!(proxy_url("socks", "::1", 7890), "socks://[::1] 7890");
        assert_eq!(
            parse_proxy_url("http://127.0.0.1 17890").as_deref(),
            Some("127.0.0.1:17890")
        );
        assert_eq!(
            parse_proxy_url("http://10.0.0.1:3128/").as_deref(),
            Some("10.0.0.1:3128")
        );
        assert_eq!(parse_proxy_url(""), None);
        assert_eq!(
            super::unix::bypass_hosts("localhost;10.*;<local>").join(","),
            "localhost,10.0.0.0/8"
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn gsettings_warnings_that_mean_nothing_was_saved_are_detected() {
        let no_bus = "(process:1): dconf-WARNING **: failed to commit changes to dconf: Cannot autolaunch D-Bus without X11 $DISPLAY";
        let memory = "GLib-GIO-Message: Using the 'memory' GSettings backend.  Your settings will not be saved or shared with other applications.";
        assert!(super::unix::gnome::setting_not_saved(no_bus));
        assert!(super::unix::gnome::setting_not_saved(memory));
        assert!(!super::unix::gnome::setting_not_saved(""));
    }
}
