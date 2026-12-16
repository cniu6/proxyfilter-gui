//! Cross-platform opt-in OS system proxy & PAC manager with snapshot/restore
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

/// Desired OS system proxy target (strictly opt-in).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum SystemProxyTarget {
    /// Manual HTTP/SOCKS server (e.g. `127.0.0.1:17890`) plus bypass list.
    Manual { server: String, bypass: String },
    /// Auto-configuration PAC script URL (e.g. `http://127.0.0.1:17890/proxy.pac`).
    Pac { url: String },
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
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SystemProxySnapshot {
    pub enabled: bool,
    pub server: Option<String>,
    pub bypass: Option<String>,
    pub pac_url: Option<String>,
    #[cfg(target_os = "macos")]
    pub macos_services: Vec<macos::ServiceProxySnapshot>,
    #[cfg(target_os = "linux")]
    pub linux_gnome: Option<linux::GnomeProxySnapshot>,
    #[cfg(target_os = "linux")]
    pub linux_kde: Option<linux::kde::KdeProxySnapshot>,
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
            ensure!(
                trimmed.contains(':'),
                "系统代理服务器地址须为 host:port 格式"
            );
            ensure!(
                !bypass.chars().any(|c| c.is_control()),
                "系统代理绕过列表包含非法控制字符"
            );
            Ok(())
        }
        SystemProxyTarget::Pac { url } => {
            let trimmed = url.trim();
            ensure!(
                trimmed.starts_with("http://") || trimmed.starts_with("https://"),
                "PAC 地址必须以 http:// 或 https:// 开头"
            );
            ensure!(
                !trimmed.chars().any(|c| c.is_control() || c.is_whitespace()),
                "PAC 地址包含非法空白或控制字符"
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
        let port_str = tail.strip_prefix(':').context("缺少端口号")?;
        let port: u16 = port_str.parse().context("端口号无效")?;
        ensure!(port != 0, "端口号不能为 0");
        Ok((host.to_owned(), port))
    } else {
        let (host, port_str) = trimmed.rsplit_once(':').context("缺少端口号")?;
        ensure!(!host.is_empty(), "主机名不能为空");
        let port: u16 = port_str.parse().context("端口号无效")?;
        ensure!(port != 0, "端口号不能为 0");
        Ok((host.to_owned(), port))
    }
}

#[derive(Default)]
struct ManagerState {
    snapshot: Option<SystemProxySnapshot>,
    active: Option<SystemProxyTarget>,
}

/// Crash-safe opt-in OS system proxy manager.
///
/// Captures the host's prior proxy state on the first `apply()` and restores it
/// verbatim on `restore()` or `Drop`.
pub struct SystemProxyManager {
    state: Mutex<ManagerState>,
}

impl Default for SystemProxyManager {
    fn default() -> Self {
        Self::new()
    }
}

impl SystemProxyManager {
    pub fn new() -> Self {
        Self {
            state: Mutex::new(ManagerState::default()),
        }
    }

    pub fn default_bypass() -> &'static str {
        DEFAULT_WINDOWS_BYPASS
    }

    pub fn is_applied(&self) -> bool {
        self.state.lock().active.is_some()
    }

    pub fn applied_target(&self) -> Option<SystemProxyTarget> {
        self.state.lock().active.clone()
    }

    /// Read live system proxy state from the host OS without modifying anything.
    pub fn read_status() -> Result<SystemProxyStatus> {
        platform_read_status()
    }

    /// Apply a manual proxy or PAC URL to the host OS, saving a one-time backup snapshot first.
    pub fn apply(&self, target: SystemProxyTarget) -> Result<()> {
        validate_target(&target)?;
        let mut guard = self.state.lock();
        if guard.snapshot.is_none() {
            guard.snapshot = Some(platform_capture_snapshot()?);
        }
        platform_apply(&target)?;
        guard.active = Some(target);
        Ok(())
    }

    /// Restore the host OS proxy configuration to its exact pre-activation snapshot.
    pub fn restore(&self) -> Result<()> {
        let mut guard = self.state.lock();
        let Some(snapshot) = guard.snapshot.take() else {
            guard.active = None;
            return Ok(());
        };
        let res = platform_restore(&snapshot);
        guard.active = None;
        res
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
mod win {
    use super::*;
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
    use windows::Win32::Networking::WinInet::{
        InternetSetOptionW, INTERNET_OPTION_REFRESH, INTERNET_OPTION_SETTINGS_CHANGED,
    };
    use windows::Win32::System::Registry::{
        RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW, HKEY,
        HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE, REG_DWORD, REG_SZ, REG_VALUE_TYPE,
    };

    const INTERNET_SETTINGS_SUBKEY: &str =
        "Software\\Microsoft\\Windows\\CurrentVersion\\Internet Settings";

    fn wide(s: &str) -> Vec<u16> {
        OsStr::new(s)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    }

    struct RegKeyGuard(HKEY);
    impl Drop for RegKeyGuard {
        fn drop(&mut self) {
            unsafe {
                let _ = RegCloseKey(self.0);
            }
        }
    }

    fn open_key(access: windows::Win32::System::Registry::REG_SAM_FLAGS) -> Result<RegKeyGuard> {
        let subkey = wide(INTERNET_SETTINGS_SUBKEY);
        let mut hkey = HKEY::default();
        let err = unsafe {
            RegOpenKeyExW(
                HKEY_CURRENT_USER,
                PCWSTR(subkey.as_ptr()),
                Some(0),
                access,
                &mut hkey,
            )
        };
        ensure!(
            err == ERROR_SUCCESS,
            "无法打开 Windows Internet Settings 注册表键 (code {})",
            err.0
        );
        Ok(RegKeyGuard(hkey))
    }

    fn query_dword(hkey: HKEY, name: &str) -> Option<u32> {
        let wname = wide(name);
        let mut kind = REG_VALUE_TYPE::default();
        let mut val = 0u32;
        let mut len = std::mem::size_of::<u32>() as u32;
        let err = unsafe {
            RegQueryValueExW(
                hkey,
                PCWSTR(wname.as_ptr()),
                None,
                Some(&mut kind),
                Some((&mut val as *mut u32).cast()),
                Some(&mut len),
            )
        };
        (err == ERROR_SUCCESS && kind == REG_DWORD).then_some(val)
    }

    fn query_string(hkey: HKEY, name: &str) -> Option<String> {
        let wname = wide(name);
        let mut kind = REG_VALUE_TYPE::default();
        let mut bytes = 0u32;
        let probe = unsafe {
            RegQueryValueExW(
                hkey,
                PCWSTR(wname.as_ptr()),
                None,
                Some(&mut kind),
                None,
                Some(&mut bytes),
            )
        };
        if probe != ERROR_SUCCESS || bytes < 2 || kind != REG_SZ {
            return None;
        }
        let mut buf = vec![0u16; (bytes as usize).div_ceil(2)];
        let err = unsafe {
            RegQueryValueExW(
                hkey,
                PCWSTR(wname.as_ptr()),
                None,
                Some(&mut kind),
                Some(buf.as_mut_ptr().cast()),
                Some(&mut bytes),
            )
        };
        if err != ERROR_SUCCESS {
            return None;
        }
        while buf.last() == Some(&0) {
            buf.pop();
        }
        Some(String::from_utf16_lossy(&buf))
    }

    fn set_dword(hkey: HKEY, name: &str, value: u32) -> Result<()> {
        let wname = wide(name);
        let raw = value.to_le_bytes();
        let err =
            unsafe { RegSetValueExW(hkey, PCWSTR(wname.as_ptr()), Some(0), REG_DWORD, Some(&raw)) };
        ensure!(
            err == ERROR_SUCCESS,
            "写入注册表 DWORD {name} 失败 (code {})",
            err.0
        );
        Ok(())
    }

    fn set_string(hkey: HKEY, name: &str, value: &str) -> Result<()> {
        let wname = wide(name);
        let wval = wide(value);
        let bytes =
            unsafe { std::slice::from_raw_parts(wval.as_ptr().cast::<u8>(), wval.len() * 2) };
        let err =
            unsafe { RegSetValueExW(hkey, PCWSTR(wname.as_ptr()), Some(0), REG_SZ, Some(bytes)) };
        ensure!(
            err == ERROR_SUCCESS,
            "写入注册表字符串 {name} 失败 (code {})",
            err.0
        );
        Ok(())
    }

    fn delete_value(hkey: HKEY, name: &str) -> Result<()> {
        let wname = wide(name);
        let err = unsafe { RegDeleteValueW(hkey, PCWSTR(wname.as_ptr())) };
        ensure!(
            err == ERROR_SUCCESS || err == ERROR_FILE_NOT_FOUND,
            "删除注册表键值 {name} 失败 (code {})",
            err.0
        );
        Ok(())
    }

    fn notify_wininet() {
        unsafe {
            let _ = InternetSetOptionW(None, INTERNET_OPTION_SETTINGS_CHANGED, None, 0);
            let _ = InternetSetOptionW(None, INTERNET_OPTION_REFRESH, None, 0);
        }
    }

    pub fn read_status() -> Result<SystemProxyStatus> {
        let key = open_key(KEY_READ)?;
        let enabled = query_dword(key.0, "ProxyEnable").unwrap_or(0) != 0;
        let server = query_string(key.0, "ProxyServer").filter(|s| !s.is_empty());
        let bypass = query_string(key.0, "ProxyOverride").filter(|s| !s.is_empty());
        let pac_url = query_string(key.0, "AutoConfigURL").filter(|s| !s.is_empty());
        Ok(SystemProxyStatus {
            enabled,
            server,
            bypass,
            pac_url,
            platform_note: "Windows WinINet (HKCU Internet Settings)".to_owned(),
        })
    }

    pub fn capture_snapshot() -> Result<SystemProxySnapshot> {
        let status = read_status()?;
        Ok(SystemProxySnapshot {
            enabled: status.enabled,
            server: status.server,
            bypass: status.bypass,
            pac_url: status.pac_url,
        })
    }

    pub fn apply(target: &SystemProxyTarget) -> Result<()> {
        let key = open_key(KEY_READ | KEY_SET_VALUE)?;
        match target {
            SystemProxyTarget::Manual { server, bypass } => {
                set_dword(key.0, "ProxyEnable", 1)?;
                set_string(key.0, "ProxyServer", server.trim())?;
                if bypass.trim().is_empty() {
                    delete_value(key.0, "ProxyOverride")?;
                } else {
                    set_string(key.0, "ProxyOverride", bypass.trim())?;
                }
                delete_value(key.0, "AutoConfigURL")?;
            }
            SystemProxyTarget::Pac { url } => {
                set_dword(key.0, "ProxyEnable", 0)?;
                set_string(key.0, "AutoConfigURL", url.trim())?;
            }
        }
        notify_wininet();
        Ok(())
    }

    pub fn restore(snapshot: &SystemProxySnapshot) -> Result<()> {
        let key = open_key(KEY_READ | KEY_SET_VALUE)?;
        set_dword(key.0, "ProxyEnable", u32::from(snapshot.enabled))?;
        match &snapshot.server {
            Some(v) => set_string(key.0, "ProxyServer", v)?,
            None => delete_value(key.0, "ProxyServer")?,
        }
        match &snapshot.bypass {
            Some(v) => set_string(key.0, "ProxyOverride", v)?,
            None => delete_value(key.0, "ProxyOverride")?,
        }
        match &snapshot.pac_url {
            Some(v) => set_string(key.0, "AutoConfigURL", v)?,
            None => delete_value(key.0, "AutoConfigURL")?,
        }
        notify_wininet();
        Ok(())
    }
}

#[cfg(target_os = "macos")]
mod macos {
    use super::*;
    use std::process::Command;

    #[derive(Debug, Clone, Default, PartialEq, Eq)]
    pub struct ServiceProxySnapshot {
        pub service: String,
        pub web_enabled: bool,
        pub web_server: String,
        pub web_port: String,
        pub secure_enabled: bool,
        pub secure_server: String,
        pub secure_port: String,
        pub pac_enabled: bool,
        pub pac_url: String,
    }

    fn run(args: &[&str]) -> Result<String> {
        let out = Command::new("networksetup")
            .args(args)
            .output()
            .with_context(|| format!("执行 networksetup {:?} 失败", args))?;
        ensure!(
            out.status.success(),
            "networksetup {:?} 返回错误: {}",
            args,
            String::from_utf8_lossy(&out.stderr).trim()
        );
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    }

    fn active_services() -> Result<Vec<String>> {
        let raw = run(&["-listallnetworkservices"])?;
        Ok(raw
            .lines()
            .skip(1)
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.starts_with('*'))
            .map(ToOwned::to_owned)
            .collect())
    }

    fn field(raw: &str, prefix: &str) -> String {
        raw.lines()
            .find_map(|l| l.strip_prefix(prefix))
            .map(str::trim)
            .unwrap_or("")
            .to_owned()
    }

    fn read_service(service: &str) -> Result<ServiceProxySnapshot> {
        let web = run(&["-getwebproxy", service])?;
        let sec = run(&["-getsecurewebproxy", service])?;
        let pac = run(&["-getautoproxyurl", service])?;
        Ok(ServiceProxySnapshot {
            service: service.to_owned(),
            web_enabled: field(&web, "Enabled:").eq_ignore_ascii_case("yes"),
            web_server: field(&web, "Server:"),
            web_port: field(&web, "Port:"),
            secure_enabled: field(&sec, "Enabled:").eq_ignore_ascii_case("yes"),
            secure_server: field(&sec, "Server:"),
            secure_port: field(&sec, "Port:"),
            pac_enabled: field(&pac, "Enabled:").eq_ignore_ascii_case("yes"),
            pac_url: field(&pac, "URL:"),
        })
    }

    pub fn read_status() -> Result<SystemProxyStatus> {
        let services = active_services()?;
        let mut status = SystemProxyStatus {
            platform_note: "macOS networksetup".to_owned(),
            ..Default::default()
        };
        for svc in services {
            if let Ok(snap) = read_service(&svc) {
                if snap.web_enabled || snap.secure_enabled {
                    status.enabled = true;
                    status.server = Some(format!("{}:{}", snap.web_server, snap.web_port));
                }
                if snap.pac_enabled && !snap.pac_url.is_empty() {
                    status.pac_url = Some(snap.pac_url);
                }
            }
        }
        Ok(status)
    }

    pub fn capture_snapshot() -> Result<SystemProxySnapshot> {
        let services = active_services()?;
        let mut macos_services = Vec::with_capacity(services.len());
        for svc in &services {
            if let Ok(snap) = read_service(svc) {
                macos_services.push(snap);
            }
        }
        Ok(SystemProxySnapshot {
            macos_services,
            ..Default::default()
        })
    }

    pub fn apply(target: &SystemProxyTarget) -> Result<()> {
        let services = active_services()?;
        ensure!(!services.is_empty(), "未找到可用的 macOS 网络服务");
        for svc in &services {
            match target {
                SystemProxyTarget::Manual { server, .. } => {
                    let (host, port) = split_host_port(server)?;
                    let port_str = port.to_string();
                    let _ = run(&["-setautoproxystate", svc, "off"]);
                    run(&["-setwebproxy", svc, &host, &port_str])?;
                    run(&["-setsecurewebproxy", svc, &host, &port_str])?;
                    run(&["-setwebproxystate", svc, "on"])?;
                    run(&["-setsecurewebproxystate", svc, "on"])?;
                }
                SystemProxyTarget::Pac { url } => {
                    let _ = run(&["-setwebproxystate", svc, "off"]);
                    let _ = run(&["-setsecurewebproxystate", svc, "off"]);
                    run(&["-setautoproxyurl", svc, url.trim()])?;
                    run(&["-setautoproxystate", svc, "on"])?;
                }
            }
        }
        Ok(())
    }

    pub fn restore(snapshot: &SystemProxySnapshot) -> Result<()> {
        for svc in &snapshot.macos_services {
            if svc.web_enabled && !svc.web_server.is_empty() {
                let _ = run(&["-setwebproxy", &svc.service, &svc.web_server, &svc.web_port]);
                let _ = run(&["-setwebproxystate", &svc.service, "on"]);
            } else {
                let _ = run(&["-setwebproxystate", &svc.service, "off"]);
            }
            if svc.secure_enabled && !svc.secure_server.is_empty() {
                let _ = run(&[
                    "-setsecurewebproxy",
                    &svc.service,
                    &svc.secure_server,
                    &svc.secure_port,
                ]);
                let _ = run(&["-setsecurewebproxystate", &svc.service, "on"]);
            } else {
                let _ = run(&["-setsecurewebproxystate", &svc.service, "off"]);
            }
            if svc.pac_enabled && !svc.pac_url.is_empty() {
                let _ = run(&["-setautoproxyurl", &svc.service, &svc.pac_url]);
                let _ = run(&["-setautoproxystate", &svc.service, "on"]);
            } else {
                let _ = run(&["-setautoproxystate", &svc.service, "off"]);
            }
        }
        Ok(())
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use super::*;
    use std::process::Command;

    #[derive(Debug, Clone, Default, PartialEq, Eq)]
    pub struct GnomeProxySnapshot {
        pub mode: String,
        pub http_host: String,
        pub http_port: String,
        pub https_host: String,
        pub https_port: String,
        pub autoconfig_url: String,
        pub socks_host: String,
        pub socks_port: String,
        /// GVariant list text, e.g. `['localhost', '127.0.0.0/8']`.
        pub ignore_hosts: String,
    }

    /// gsettings warnings that mean the write never reached dconf.
    pub(super) fn setting_not_saved(stderr: &str) -> bool {
        stderr.contains("failed to commit changes to dconf")
            || stderr.contains("'memory' GSettings backend")
    }

    /// Convert the Windows-style bypass list into GNOME `ignore-hosts`.
    pub(super) fn gnome_ignore_hosts(bypass: &str) -> String {
        let quoted: Vec<String> = bypass_hosts(bypass)
            .iter()
            .map(|h| format!("'{}'", h.replace(['\\', '\''], "")))
            .collect();
        format!("[{}]", quoted.join(", "))
    }

    /// Windows-style bypass list (`10.*;172.2?.*;<local>`) as plain hosts and
    /// CIDR ranges that Linux desktops understand.
    pub(super) fn bypass_hosts(bypass: &str) -> Vec<String> {
        let mut hosts: Vec<String> = Vec::new();
        let mut push = |h: String| {
            if !h.is_empty() && !hosts.contains(&h) {
                hosts.push(h);
            }
        };
        for item in bypass.split([';', ',']).map(str::trim) {
            match item {
                "" | "<local>" => {}
                "172.2?.*" => (20..=29).for_each(|n| push(format!("172.{n}.0.0/16"))),
                _ => {
                    let item = item.trim_start_matches('[').trim_end_matches(']');
                    push(wildcard_to_cidr(item).unwrap_or_else(|| item.to_owned()));
                }
            }
        }
        hosts
    }

    /// `10.*` → `10.0.0.0/8`, `192.168.*` → `192.168.0.0/16`.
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

    fn get(schema: &str, key: &str) -> Result<String> {
        let out = Command::new("gsettings")
            .args(["get", schema, key])
            .output()
            .context("无法执行 gsettings（仅支持 GNOME 桌面环境）")?;
        ensure!(
            out.status.success(),
            "gsettings get {schema} {key} 失败: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
        Ok(String::from_utf8_lossy(&out.stdout)
            .trim()
            .trim_matches('\'')
            .to_owned())
    }

    /// Raw GVariant text, kept as-is so lists restore exactly.
    fn get_raw(schema: &str, key: &str) -> Result<String> {
        let out = Command::new("gsettings")
            .args(["get", schema, key])
            .output()?;
        ensure!(out.status.success(), "gsettings get {schema} {key} 失败");
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
    }

    fn set(schema: &str, key: &str, val: &str) -> Result<()> {
        let out = Command::new("gsettings")
            .args(["set", schema, key, val])
            .output()
            .context("无法执行 gsettings set")?;
        let stderr = String::from_utf8_lossy(&out.stderr);
        ensure!(
            out.status.success(),
            "gsettings set {schema} {key} 失败: {}",
            stderr.trim()
        );
        // gsettings exits 0 even when nothing was saved (no session bus, or
        // the in-memory backend), so a "success" there would be a lie.
        ensure!(
            !setting_not_saved(&stderr),
            "gsettings 没有保存设置（找不到桌面会话的 D-Bus，常见于 sudo/root 或无桌面环境）: {}",
            stderr.trim()
        );
        Ok(())
    }

    fn gnome_read_status() -> Result<SystemProxyStatus> {
        let mode = get("org.gnome.system.proxy", "mode")?;
        let http_host = get("org.gnome.system.proxy.http", "host").unwrap_or_default();
        let http_port = get("org.gnome.system.proxy.http", "port").unwrap_or_default();
        let pac = get("org.gnome.system.proxy", "autoconfig-url").unwrap_or_default();
        Ok(SystemProxyStatus {
            enabled: mode == "manual",
            server: (!http_host.is_empty()).then(|| format!("{http_host}:{http_port}")),
            bypass: None,
            pac_url: (mode == "auto" && !pac.is_empty()).then_some(pac),
            platform_note: format!("Linux GNOME gsettings (mode={mode})"),
        })
    }

    fn gnome_capture_snapshot() -> Result<SystemProxySnapshot> {
        let gnome = GnomeProxySnapshot {
            mode: get("org.gnome.system.proxy", "mode")?,
            http_host: get("org.gnome.system.proxy.http", "host").unwrap_or_default(),
            http_port: get("org.gnome.system.proxy.http", "port").unwrap_or_else(|_| "0".into()),
            https_host: get("org.gnome.system.proxy.https", "host").unwrap_or_default(),
            https_port: get("org.gnome.system.proxy.https", "port").unwrap_or_else(|_| "0".into()),
            autoconfig_url: get("org.gnome.system.proxy", "autoconfig-url").unwrap_or_default(),
            socks_host: get("org.gnome.system.proxy.socks", "host").unwrap_or_default(),
            socks_port: get("org.gnome.system.proxy.socks", "port").unwrap_or_else(|_| "0".into()),
            ignore_hosts: get_raw("org.gnome.system.proxy", "ignore-hosts").unwrap_or_default(),
        };
        Ok(SystemProxySnapshot {
            linux_gnome: Some(gnome),
            ..Default::default()
        })
    }

    fn gnome_apply(target: &SystemProxyTarget) -> Result<()> {
        match target {
            SystemProxyTarget::Manual { server, bypass } => {
                let (host, port) = split_host_port(server)?;
                let port_str = port.to_string();
                // The mixed port speaks HTTP, CONNECT and SOCKS5, so point all three at it.
                for schema in [
                    "org.gnome.system.proxy.http",
                    "org.gnome.system.proxy.https",
                    "org.gnome.system.proxy.socks",
                ] {
                    set(schema, "host", &format!("'{host}'"))?;
                    set(schema, "port", &port_str)?;
                }
                if !bypass.trim().is_empty() {
                    set(
                        "org.gnome.system.proxy",
                        "ignore-hosts",
                        &gnome_ignore_hosts(bypass),
                    )?;
                }
                set("org.gnome.system.proxy", "mode", "'manual'")?;
            }
            SystemProxyTarget::Pac { url } => {
                set(
                    "org.gnome.system.proxy",
                    "autoconfig-url",
                    &format!("'{}'", url.trim()),
                )?;
                set("org.gnome.system.proxy", "mode", "'auto'")?;
            }
        }
        let want = match target {
            SystemProxyTarget::Manual { .. } => "manual",
            SystemProxyTarget::Pac { .. } => "auto",
        };
        let mode = get("org.gnome.system.proxy", "mode")?;
        ensure!(
            mode == want,
            "写入后读回的 GNOME 代理模式是 {mode}，不是 {want}，设置没有生效"
        );
        Ok(())
    }

    fn gnome_restore(g: &GnomeProxySnapshot) -> Result<()> {
        let _ = set(
            "org.gnome.system.proxy.http",
            "host",
            &format!("'{}'", g.http_host),
        );
        let _ = set("org.gnome.system.proxy.http", "port", &g.http_port);
        let _ = set(
            "org.gnome.system.proxy.https",
            "host",
            &format!("'{}'", g.https_host),
        );
        let _ = set("org.gnome.system.proxy.https", "port", &g.https_port);
        let _ = set(
            "org.gnome.system.proxy.socks",
            "host",
            &format!("'{}'", g.socks_host),
        );
        let _ = set("org.gnome.system.proxy.socks", "port", &g.socks_port);
        if !g.ignore_hosts.is_empty() {
            let _ = set("org.gnome.system.proxy", "ignore-hosts", &g.ignore_hosts);
        }
        let _ = set(
            "org.gnome.system.proxy",
            "autoconfig-url",
            &format!("'{}'", g.autoconfig_url),
        );
        set("org.gnome.system.proxy", "mode", &format!("'{}'", g.mode))
    }

    /// True inside a KDE Plasma session, whose apps read `kioslaverc` and
    /// ignore GNOME's settings.
    pub(super) fn is_kde(current_desktop: Option<&str>, full_session: Option<&str>) -> bool {
        current_desktop.is_some_and(|d| d.split(':').any(|p| p.eq_ignore_ascii_case("KDE")))
            || full_session.is_some_and(|v| v.eq_ignore_ascii_case("true"))
    }

    fn running_kde() -> bool {
        let desktop = std::env::var("XDG_CURRENT_DESKTOP").ok();
        let session = std::env::var("KDE_FULL_SESSION").ok();
        is_kde(desktop.as_deref(), session.as_deref())
    }

    pub fn read_status() -> Result<SystemProxyStatus> {
        if running_kde() {
            kde::read_status()
        } else {
            gnome_read_status()
        }
    }

    pub fn capture_snapshot() -> Result<SystemProxySnapshot> {
        if running_kde() {
            Ok(SystemProxySnapshot {
                linux_kde: Some(kde::capture()?),
                ..Default::default()
            })
        } else {
            gnome_capture_snapshot()
        }
    }

    pub fn apply(target: &SystemProxyTarget) -> Result<()> {
        if running_kde() {
            kde::apply(target)
        } else {
            gnome_apply(target)
        }
    }

    pub fn restore(snapshot: &SystemProxySnapshot) -> Result<()> {
        if let Some(k) = &snapshot.linux_kde {
            kde::restore(k)?;
        }
        if let Some(g) = &snapshot.linux_gnome {
            gnome_restore(g)?;
        }
        Ok(())
    }

    /// KDE Plasma proxy settings in `kioslaverc` `[Proxy Settings]`.
    pub mod kde {
        use super::super::*;
        use std::process::Command;

        const FILE: &str = "kioslaverc";
        const GROUP: &str = "Proxy Settings";
        /// Every key this module may write, so restore puts each one back.
        pub(crate) const KEYS: [&str; 7] = [
            "ProxyType",
            "httpProxy",
            "httpsProxy",
            "socksProxy",
            "NoProxyFor",
            "ReversedException",
            "Proxy Config Script",
        ];
        /// `kreadconfig` prints its `--default` for a missing key; this
        /// marker lets a missing key be told apart from an empty one.
        const ABSENT: &str = "__proxyfilter_absent__";

        #[derive(Debug, Clone, Default, PartialEq, Eq)]
        pub struct KdeProxySnapshot {
            /// Each key in `KEYS` with its value, `None` when it was absent.
            pub values: Vec<(String, Option<String>)>,
        }

        fn find(names: &[&'static str]) -> Option<&'static str> {
            let path = std::env::var_os("PATH")?;
            names
                .iter()
                .copied()
                .find(|name| std::env::split_paths(&path).any(|dir| dir.join(name).is_file()))
        }

        fn writer() -> Result<&'static str> {
            find(&["kwriteconfig6", "kwriteconfig5"])
                .context("找不到 kwriteconfig6 或 kwriteconfig5，无法写入 KDE 代理设置")
        }

        fn reader() -> Result<&'static str> {
            find(&["kreadconfig6", "kreadconfig5"])
                .context("找不到 kreadconfig6 或 kreadconfig5，无法读取 KDE 代理设置")
        }

        fn read(key: &str) -> Result<Option<String>> {
            let tool = reader()?;
            let out = Command::new(tool)
                .args([
                    "--file",
                    FILE,
                    "--group",
                    GROUP,
                    "--key",
                    key,
                    "--default",
                    ABSENT,
                ])
                .output()
                .with_context(|| format!("执行 {tool} 失败"))?;
            ensure!(
                out.status.success(),
                "{tool} 读取 {key} 失败: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            );
            let value = String::from_utf8_lossy(&out.stdout)
                .trim_end_matches('\n')
                .to_owned();
            Ok((value != ABSENT).then_some(value))
        }

        fn write(key: &str, value: Option<&str>) -> Result<()> {
            let tool = writer()?;
            let mut cmd = Command::new(tool);
            cmd.args(["--file", FILE, "--group", GROUP, "--key", key]);
            match value {
                Some(v) => cmd.arg(v),
                None => cmd.arg("--delete"),
            };
            let out = cmd.output().with_context(|| format!("执行 {tool} 失败"))?;
            ensure!(
                out.status.success(),
                "{tool} 写入 {key} 失败: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            );
            Ok(())
        }

        /// Ask running KIO workers to reread the proxy settings. Apps that
        /// are not KIO based read the file on their next start.
        fn notify() {
            let _ = Command::new("dbus-send")
                .args([
                    "--type=signal",
                    "/KIO/Scheduler",
                    "org.kde.KIO.Scheduler.reparseSlaveConfiguration",
                    "string:",
                ])
                .output();
        }

        /// KDE's own format: scheme, host, a space, then the port.
        pub(crate) fn proxy_url(scheme: &str, host: &str, port: u16) -> String {
            if host.contains(':') {
                format!("{scheme}://[{host}] {port}")
            } else {
                format!("{scheme}://{host} {port}")
            }
        }

        /// `http://127.0.0.1 7890` (or `http://h:7890`) back to `127.0.0.1:7890`.
        pub(crate) fn parse_proxy_url(raw: &str) -> Option<String> {
            let rest = raw.split_once("://").map_or(raw, |(_, r)| r).trim();
            if rest.is_empty() {
                return None;
            }
            Some(match rest.rsplit_once(' ') {
                Some((host, port)) => format!("{}:{}", host.trim(), port.trim()),
                None => rest.trim_end_matches('/').to_owned(),
            })
        }

        pub fn read_status() -> Result<SystemProxyStatus> {
            let kind = read("ProxyType")?.unwrap_or_default();
            let http = read("httpProxy")?.unwrap_or_default();
            let script = read("Proxy Config Script")?.unwrap_or_default();
            Ok(SystemProxyStatus {
                enabled: kind == "1",
                server: (kind == "1").then(|| parse_proxy_url(&http)).flatten(),
                bypass: read("NoProxyFor")?.filter(|v| !v.is_empty()),
                pac_url: (kind == "2" && !script.is_empty()).then_some(script),
                platform_note: format!("Linux KDE kioslaverc (ProxyType={kind})"),
            })
        }

        pub fn capture() -> Result<KdeProxySnapshot> {
            let mut values = Vec::with_capacity(KEYS.len());
            for key in KEYS {
                values.push((key.to_owned(), read(key)?));
            }
            Ok(KdeProxySnapshot { values })
        }

        pub fn apply(target: &SystemProxyTarget) -> Result<()> {
            let want = match target {
                SystemProxyTarget::Manual { server, bypass } => {
                    let (host, port) = split_host_port(server)?;
                    // The mixed port speaks HTTP, CONNECT and SOCKS5.
                    write("httpProxy", Some(&proxy_url("http", &host, port)))?;
                    write("httpsProxy", Some(&proxy_url("http", &host, port)))?;
                    write("socksProxy", Some(&proxy_url("socks", &host, port)))?;
                    if !bypass.trim().is_empty() {
                        let hosts = super::bypass_hosts(bypass).join(",");
                        write("NoProxyFor", Some(&hosts))?;
                        write("ReversedException", Some("false"))?;
                    }
                    write("ProxyType", Some("1"))?;
                    "1"
                }
                SystemProxyTarget::Pac { url } => {
                    write("Proxy Config Script", Some(url.trim()))?;
                    write("ProxyType", Some("2"))?;
                    "2"
                }
            };
            notify();
            let got = read("ProxyType")?.unwrap_or_default();
            ensure!(
                got == want,
                "写入后读回的 KDE 代理类型是 {got}，不是 {want}，设置没有生效"
            );
            Ok(())
        }

        pub fn restore(snapshot: &KdeProxySnapshot) -> Result<()> {
            let mut first_error = None;
            for (key, value) in &snapshot.values {
                if let Err(err) = write(key, value.as_deref()) {
                    first_error.get_or_insert(err);
                }
            }
            notify();
            first_error.map_or(Ok(()), Err)
        }
    }
}

fn platform_read_status() -> Result<SystemProxyStatus> {
    #[cfg(windows)]
    {
        win::read_status()
    }
    #[cfg(target_os = "macos")]
    {
        macos::read_status()
    }
    #[cfg(target_os = "linux")]
    {
        linux::read_status()
    }
    #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
    {
        bail!("当前平台不支持系统代理读取")
    }
}

fn platform_capture_snapshot() -> Result<SystemProxySnapshot> {
    #[cfg(windows)]
    {
        win::capture_snapshot()
    }
    #[cfg(target_os = "macos")]
    {
        macos::capture_snapshot()
    }
    #[cfg(target_os = "linux")]
    {
        linux::capture_snapshot()
    }
    #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
    {
        bail!("当前平台不支持系统代理备份")
    }
}

fn platform_apply(target: &SystemProxyTarget) -> Result<()> {
    #[cfg(windows)]
    {
        win::apply(target)
    }
    #[cfg(target_os = "macos")]
    {
        macos::apply(target)
    }
    #[cfg(target_os = "linux")]
    {
        linux::apply(target)
    }
    #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
    {
        let _ = target;
        bail!("当前平台不支持写入系统代理")
    }
}

fn platform_restore(snapshot: &SystemProxySnapshot) -> Result<()> {
    #[cfg(windows)]
    {
        win::restore(snapshot)
    }
    #[cfg(target_os = "macos")]
    {
        macos::restore(snapshot)
    }
    #[cfg(target_os = "linux")]
    {
        linux::restore(snapshot)
    }
    #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
    {
        let _ = snapshot;
        bail!("当前平台不支持恢复系统代理")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_manual_and_pac_targets_strictly() {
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
        assert!(validate_target(&SystemProxyTarget::Pac {
            url: "http://127.0.0.1:17890/proxy.pac".into(),
        })
        .is_ok());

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
            SystemProxyTarget::Pac {
                url: "file:///etc/passwd".into(),
            },
            SystemProxyTarget::Pac {
                url: "http://127.0.0.1:8080/pac bad".into(),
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
        let list = super::linux::gnome_ignore_hosts(DEFAULT_WINDOWS_BYPASS);
        assert!(list.starts_with("['localhost', '127.0.0.0/8', '10.0.0.0/8', '172.16.0.0/16'"));
        assert!(list.contains("'172.25.0.0/16'"));
        assert!(list.contains("'192.168.0.0/16'"));
        assert!(list.ends_with("'::1']"));
        assert!(!list.contains("<local>"));
        assert_eq!(
            super::linux::gnome_ignore_hosts("*.corp.example;'x"),
            "['*.corp.example', 'x']"
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn kde_session_is_detected_from_the_environment() {
        use super::linux::is_kde;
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
        use super::linux::kde::{parse_proxy_url, proxy_url};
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
            super::linux::bypass_hosts("localhost;10.*;<local>").join(","),
            "localhost,10.0.0.0/8"
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn gsettings_warnings_that_mean_nothing_was_saved_are_detected() {
        let no_bus = "(process:1): dconf-WARNING **: failed to commit changes to dconf: Cannot autolaunch D-Bus without X11 $DISPLAY";
        let memory = "GLib-GIO-Message: Using the 'memory' GSettings backend.  Your settings will not be saved or shared with other applications.";
        assert!(super::linux::setting_not_saved(no_bus));
        assert!(super::linux::setting_not_saved(memory));
        assert!(!super::linux::setting_not_saved(""));
    }
}
