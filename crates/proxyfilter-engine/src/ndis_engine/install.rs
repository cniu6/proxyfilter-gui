//! Installing the WinpkFilter driver from NT KERNEL's own installer, which the
//! packages carry unmodified, and removing it again.
//!
//! An install that was already there, from another program or by hand, is used
//! as it is: never upgraded, never removed. Only one this program made is
//! marked as ours, and only a marked one is removed.

use super::NdisStage;
use anyhow::{anyhow, bail, ensure, Context, Result};
use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::NetworkManagement::IpHelper::GetBestInterface;
use windows::Win32::System::Registry::{
    RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW, HKEY_LOCAL_MACHINE, REG_SZ, RRF_RT_ANY,
    RRF_RT_REG_SZ,
};

/// The installer's file name in `drivers\<arch>\` beside the program.
pub(crate) const FILE: &str = "WinpkFilter.msi";
/// Release 3.6.2 from NT KERNEL's download page: SHA-256 and MSI product code.
/// A newer release must keep the old product codes removable.
const PINS: &[(&str, &str, &str)] = &[
    (
        "amd64",
        "9C388C0B7F189F7FA98720BAE2CAECF7D64F30910838B80B438ECF8956B8502C",
        "{4EC4289E-7F4B-424C-8EA9-B7AC9850FFBE}",
    ),
    (
        "arm64",
        "B13C6832C9E5C0C14948BBF5C17CCBE65DFF55C0F6069DF01494D97EBD1F3D69",
        "{E59134C2-66A4-4F9C-AA5C-3D717B5BCFA5}",
    ),
    (
        "x86",
        "FF882C295F9BB0C4465B179E912AD2D2C41EADC053142BD2F125F49A85EE4E1F",
        "{08C84C3C-9221-4640-BE54-B8DC23D29BD9}",
    ),
];
/// Where the mark for "we installed it" lives; the uninstaller reads it too.
const MARK_KEY: PCWSTR = w!(r"SOFTWARE\ProxyFilterGUI");
const MARK_VALUE: PCWSTR = w!("WinpkFilterProduct");
const REBOOT_REQUIRED: i32 = 3010;
/// Longer than any healthy install; past this the start gives up and says so.
const INSTALLER_LIMIT: Duration = Duration::from_secs(180);
const ANOTHER_INSTALL_RUNNING: i32 = 1618;

#[cfg(proxyfilter_embedded_ndis)]
const EMBEDDED: Option<&[u8]> = Some(include_bytes!(concat!(
    env!("OUT_DIR"),
    "/embedded_winpkfilter.msi"
)));
#[cfg(not(proxyfilter_embedded_ndis))]
const EMBEDDED: Option<&[u8]> = None;

fn pin() -> Option<(&'static str, &'static str)> {
    let arch = crate::os_compat::driver_arch_dir();
    PINS.iter()
        .find(|p| p.0 == arch)
        .map(|&(_, sha, product)| (sha, product))
}

fn beside_exe() -> Option<PathBuf> {
    crate::os_compat::locate_runtime_binary(FILE, None)
}

/// Whether this program carries an installer it can use here.
pub(crate) fn bundled() -> bool {
    (EMBEDDED.is_some() || beside_exe().is_some()) && !foreign_system()
}

fn registry_has(key: PCWSTR, value: PCWSTR) -> bool {
    // SAFETY: a read that only asks whether the value exists.
    unsafe {
        RegGetValueW(HKEY_LOCAL_MACHINE, key, value, RRF_RT_ANY, None, None, None) == ERROR_SUCCESS
    }
}

/// Whether the system is of another architecture than this program, as when a
/// 32-bit or an emulated copy runs: its installer's driver could not load. This
/// key holds the system's own architecture and is the same for every process.
fn foreign_system() -> bool {
    let mut text = [0u16; 16];
    let mut size = std::mem::size_of_val(&text) as u32;
    // SAFETY: the buffer and its size in bytes describe the same array.
    let status = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            w!(r"SYSTEM\CurrentControlSet\Control\Session Manager\Environment"),
            w!("PROCESSOR_ARCHITECTURE"),
            RRF_RT_REG_SZ,
            None,
            Some(text.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    let used = (size as usize / 2).saturating_sub(1).min(text.len());
    status == ERROR_SUCCESS
        && !String::from_utf16_lossy(&text[..used])
            .eq_ignore_ascii_case(crate::os_compat::driver_arch_dir())
}

/// Any WinpkFilter on this computer, whoever put it there.
fn present() -> bool {
    registry_has(
        w!(r"SOFTWARE\NTKernelResources\WinpkFilter"),
        w!("InstallLocation"),
    ) || registry_has(w!(r"SYSTEM\CurrentControlSet\Services\ndisrd"), w!("Type"))
}

fn marked_product() -> Option<String> {
    let mut text = [0u16; 64];
    let mut size = std::mem::size_of_val(&text) as u32;
    // SAFETY: the buffer and its size in bytes describe the same array.
    let status = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            MARK_KEY,
            MARK_VALUE,
            RRF_RT_REG_SZ,
            None,
            Some(text.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    let used = (size as usize / 2).saturating_sub(1).min(text.len());
    (status == ERROR_SUCCESS).then(|| String::from_utf16_lossy(&text[..used]))
}

fn mark(product: &str) -> Result<()> {
    let text: Vec<u16> = product.encode_utf16().chain([0]).collect();
    // SAFETY: `text` is NUL-terminated and its length is given in bytes.
    let status = unsafe {
        RegSetKeyValueW(
            HKEY_LOCAL_MACHINE,
            MARK_KEY,
            MARK_VALUE,
            REG_SZ.0,
            Some(text.as_ptr().cast()),
            (text.len() * 2) as u32,
        )
    };
    ensure!(
        status == ERROR_SUCCESS,
        "无法记录驱动安装（注册表写入失败）"
    );
    Ok(())
}

fn unmark() {
    // SAFETY: deletes one value of our own key; absent is fine.
    let _ = unsafe { RegDeleteKeyValueW(HKEY_LOCAL_MACHINE, MARK_KEY, MARK_VALUE) };
}

/// `msiexec` from the system folder, never from `PATH` or the environment.
fn msiexec() -> Result<Command> {
    use windows::Win32::System::SystemInformation::GetSystemDirectoryW;
    let mut dir = [0u16; 260];
    // SAFETY: the API writes at most the buffer's length.
    let len = unsafe { GetSystemDirectoryW(Some(&mut dir)) } as usize;
    ensure!(len > 0 && len < dir.len(), "找不到系统目录");
    let mut command =
        Command::new(PathBuf::from(OsString::from_wide(&dir[..len])).join("msiexec.exe"));
    // CREATE_NO_WINDOW.
    command.creation_flags(0x0800_0000);
    Ok(command)
}

fn run(mut command: Command) -> Result<i32> {
    let mut child = command.spawn().context("无法启动 msiexec")?;
    let deadline = Instant::now() + INSTALLER_LIMIT;
    loop {
        if let Some(status) = child.try_wait().context("无法等待 msiexec")? {
            return status.code().context("msiexec 异常退出");
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            bail!("Windows Installer 超过 3 分钟没有结束。请关掉其他安装程序或重启电脑后再试");
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// The installer's bytes, verified against the pinned release.
fn installer(sha: &str) -> Result<Vec<u8>> {
    let bytes = match EMBEDDED {
        Some(bytes) => bytes.to_vec(),
        None => {
            let path = beside_exe().context("本程序没有附带 WinpkFilter 安装包")?;
            std::fs::read(&path).context("无法读取 WinpkFilter 安装包")?
        }
    };
    let actual: String = ring::digest::digest(&ring::digest::SHA256, &bytes)
        .as_ref()
        .iter()
        .map(|b| format!("{b:02X}"))
        .collect();
    ensure!(actual == sha, "WinpkFilter 安装包校验不符，拒绝运行");
    Ok(bytes)
}

fn answers_within(limit: Duration) -> bool {
    let deadline = Instant::now() + limit;
    loop {
        if super::driver_installed() {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}

/// Whether there is a way out of this computer.
fn has_route() -> bool {
    let mut index = 0;
    // SAFETY: a routing table lookup with a valid output.
    unsafe { GetBestInterface(u32::from_ne_bytes([1, 1, 1, 1]), &mut index) == 0 }
}

/// Installing or removing a filter driver restarts the network adapters, and
/// their routes come back a while later. Nothing that needs the network may
/// start before that.
fn wait_for_network(was_online: bool) {
    if !was_online {
        return;
    }
    let deadline = Instant::now() + Duration::from_secs(60);
    let mut steady = 0;
    while steady < 3 && Instant::now() < deadline {
        std::thread::sleep(Duration::from_secs(1));
        steady = if has_route() { steady + 1 } else { 0 };
    }
}

/// Make sure a driver is there, installing the bundled one if the computer has
/// none. Needs administrator rights.
pub(crate) fn ensure_driver(stage: &dyn Fn(NdisStage)) -> Result<()> {
    if super::driver_installed() {
        return Ok(());
    }
    ensure!(
        !foreign_system(),
        "这个版本的 ProxyFilterGUI 和系统架构不一致，装不了驱动，请下载对应架构的版本"
    );
    if present() {
        // Maybe still starting; otherwise it is not ours to replace.
        ensure!(
            answers_within(Duration::from_secs(5)),
            "电脑上已装有 WinpkFilter 但打不开，请重启电脑，或在“应用和功能”里修复或卸载它"
        );
        return Ok(());
    }
    let (sha, product) = pin().context("没有适用于这台电脑的 WinpkFilter 安装包")?;
    stage(NdisStage::Verifying);
    let bytes = installer(sha)?;
    // Administrators only, and locked, so nothing can swap it before msiexec.
    let (path, _files) = crate::embedded_drivers::staged_installer(FILE, &bytes)?;
    let mut command = msiexec()?;
    command.arg("/i").arg(&path).args(["/qn", "/norestart"]);
    let online = has_route();
    stage(NdisStage::Installing);
    let code = run(command)?;
    stage(NdisStage::Network);
    wait_for_network(online);
    match code {
        0 => {}
        REBOOT_REQUIRED => {
            mark(product)?;
            bail!("WinpkFilter 驱动已安装，需要重启电脑后生效")
        }
        ANOTHER_INSTALL_RUNNING => bail!("另一个安装程序正在运行，请稍后再启动"),
        code => return Err(anyhow!("WinpkFilter 驱动安装失败（msiexec 退出码 {code}）")),
    }
    mark(product)?;
    stage(NdisStage::Starting);
    ensure!(
        answers_within(Duration::from_secs(30)),
        "WinpkFilter 驱动装好了但还打不开，请重启电脑"
    );
    Ok(())
}

/// Remove the driver if this program installed it. `false` when there is
/// nothing of ours to remove. Needs administrator rights.
pub(crate) fn remove_driver() -> Result<bool> {
    let Some(product) = marked_product() else {
        return Ok(false);
    };
    // Only a product code of a release we ship is ever handed to msiexec.
    ensure!(
        PINS.iter().any(|p| p.2 == product),
        "记录的驱动产品代码不认识，请在“应用和功能”里卸载 Windows Packet Filter"
    );
    let mut command = msiexec()?;
    command.args(["/x", &product, "/qn", "/norestart"]);
    let online = has_route();
    let code = run(command)?;
    wait_for_network(online);
    match code {
        // 1605: already removed by hand.
        0 | 1605 | REBOOT_REQUIRED => {
            unmark();
            Ok(true)
        }
        code => Err(anyhow!("WinpkFilter 驱动卸载失败（msiexec 退出码 {code}）")),
    }
}
