//! Current-user WinINet proxy settings.
use super::*;
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_MORE_DATA, ERROR_SUCCESS};
use windows::Win32::Networking::WinInet::{
    InternetSetOptionW, INTERNET_OPTION_REFRESH, INTERNET_OPTION_SETTINGS_CHANGED,
};
use windows::Win32::System::Registry::{
    RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW, HKEY,
    HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE, REG_DWORD, REG_EXPAND_SZ, REG_SZ, REG_VALUE_TYPE,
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
    if probe != ERROR_SUCCESS || bytes < 2 || (kind != REG_SZ && kind != REG_EXPAND_SZ) {
        return None;
    }
    for _ in 0..4 {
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
        if err == ERROR_MORE_DATA {
            continue;
        }
        if err != ERROR_SUCCESS || (kind != REG_SZ && kind != REG_EXPAND_SZ) {
            return None;
        }
        buf.truncate((bytes as usize) / 2);
        while buf.last() == Some(&0) {
            buf.pop();
        }
        return Some(String::from_utf16_lossy(&buf));
    }
    None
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
    let bytes = unsafe { std::slice::from_raw_parts(wval.as_ptr().cast::<u8>(), wval.len() * 2) };
    let err = unsafe { RegSetValueExW(hkey, PCWSTR(wname.as_ptr()), Some(0), REG_SZ, Some(bytes)) };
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
