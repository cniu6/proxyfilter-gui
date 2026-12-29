//! Registry, `CiTool` and `shutdown` calls behind [`super`].

use super::{classify, enforced, DriverBlocks, MemoryIntegrity};
use anyhow::{bail, ensure, Context, Result};
use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Registry::{
    RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW, HKEY_LOCAL_MACHINE, REG_DWORD, RRF_RT_ANY,
    RRF_RT_REG_DWORD,
};
use windows::Win32::System::SystemInformation::GetSystemDirectoryW;

const GUARD: PCWSTR = w!(r"SYSTEM\CurrentControlSet\Control\DeviceGuard");
const HVCI: PCWSTR =
    w!(r"SYSTEM\CurrentControlSet\Control\DeviceGuard\Scenarios\HypervisorEnforcedCodeIntegrity");
const GROUP_POLICY: PCWSTR = w!(r"SOFTWARE\Policies\Microsoft\Windows\DeviceGuard");
const DEVICE_MANAGEMENT: PCWSTR =
    w!(r"SOFTWARE\Microsoft\PolicyManager\current\device\VirtualizationBasedTechnology");
const POLICY_VALUE: PCWSTR = w!("HypervisorEnforcedCodeIntegrity");
/// Set while memory integrity is off because this program turned it off.
const MARK_KEY: PCWSTR = w!(r"SOFTWARE\ProxyFilterGUI");
const MARK_VALUE: PCWSTR = w!("MemoryIntegrityWasOn");

fn dword(key: PCWSTR, value: PCWSTR) -> Option<u32> {
    let mut data = 0u32;
    let mut size = 4u32;
    // SAFETY: the buffer and its size describe the same four bytes.
    let status = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            key,
            value,
            RRF_RT_REG_DWORD,
            None,
            Some(std::ptr::addr_of_mut!(data).cast()),
            Some(&mut size),
        )
    };
    (status == ERROR_SUCCESS).then_some(data)
}

fn exists(key: PCWSTR, value: PCWSTR) -> bool {
    // SAFETY: a read that only asks whether the value exists.
    unsafe {
        RegGetValueW(HKEY_LOCAL_MACHINE, key, value, RRF_RT_ANY, None, None, None) == ERROR_SUCCESS
    }
}

fn write_dword(key: PCWSTR, value: PCWSTR, data: u32) -> Result<()> {
    // SAFETY: `data` lives across the call and its size is given.
    let status = unsafe {
        RegSetKeyValueW(
            HKEY_LOCAL_MACHINE,
            key,
            value,
            REG_DWORD.0,
            Some(std::ptr::addr_of!(data).cast()),
            4,
        )
    };
    ensure!(
        status == ERROR_SUCCESS,
        "写入注册表失败（需要管理员权限，错误 {}）",
        status.0
    );
    Ok(())
}

fn memory_integrity() -> MemoryIntegrity {
    let enabled = dword(HVCI, w!("Enabled")).is_some_and(|v| v != 0);
    let locked = dword(HVCI, w!("Locked")).is_some_and(|v| v != 0)
        || dword(GUARD, w!("Locked")).is_some_and(|v| v != 0);
    let managed = exists(GROUP_POLICY, POLICY_VALUE) || exists(DEVICE_MANAGEMENT, POLICY_VALUE);
    classify(enabled, locked, managed)
}

/// A program in the system folder, never one found on `PATH`.
fn system_program(name: &str) -> Result<Command> {
    let mut dir = [0u16; 260];
    // SAFETY: the API writes at most the buffer's length.
    let len = unsafe { GetSystemDirectoryW(Some(&mut dir)) } as usize;
    ensure!(len > 0 && len < dir.len(), "找不到系统目录");
    let mut command = Command::new(PathBuf::from(OsString::from_wide(&dir[..len])).join(name));
    // CREATE_NO_WINDOW.
    command.creation_flags(0x0800_0000).stdin(Stdio::null());
    Ok(command)
}

fn driver_policy_enforced() -> bool {
    // Windows without CiTool predates the Windows Driver Policy.
    let Ok(mut command) = system_program("CiTool.exe") else {
        return false;
    };
    command
        .args(["-lp", "-json"])
        .output()
        .is_ok_and(|out| enforced(&String::from_utf8_lossy(&out.stdout)))
}

/// Reads only. Takes about a second, for `CiTool`.
pub fn driver_blocks() -> DriverBlocks {
    DriverBlocks {
        memory_integrity: memory_integrity(),
        driver_policy: driver_policy_enforced(),
    }
}

/// Turn memory integrity on or off from the next restart. Needs administrator
/// rights, and refuses a setting an organization or the firmware holds.
pub fn set_memory_integrity(enabled: bool) -> Result<()> {
    match memory_integrity() {
        MemoryIntegrity::Managed => bail!("内存完整性由组织策略管理，本软件不修改"),
        MemoryIntegrity::Locked => bail!("内存完整性已在固件里锁定，软件改不了"),
        MemoryIntegrity::On if !enabled => write_dword(MARK_KEY, MARK_VALUE, 1)?,
        _ => {}
    }
    write_dword(HVCI, w!("Enabled"), enabled.into())?;
    if enabled {
        // SAFETY: deletes one value of our own key; absent is fine.
        let _ = unsafe { RegDeleteKeyValueW(HKEY_LOCAL_MACHINE, MARK_KEY, MARK_VALUE) };
    }
    Ok(())
}

pub fn memory_integrity_turned_off_here() -> bool {
    exists(MARK_KEY, MARK_VALUE) && memory_integrity() == MemoryIntegrity::Off
}

/// Restart Windows a few seconds from now.
pub fn restart_windows() -> Result<()> {
    let status = system_program("shutdown.exe")?
        .args(["/r", "/t", "5"])
        .status()
        .context("无法启动 shutdown")?;
    ensure!(status.success(), "Windows 没有接受重启请求");
    Ok(())
}
