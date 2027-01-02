//! Runtime OS version, CPU architecture, security posture (Admin / Secure Boot /
//! HVCI / TestSigning) and external signed driver (`wintun.dll`, `WinDivert.dll`)
//! discovery across Windows 7–11 (x64/ARM64/x86), Linux, and macOS.

mod deps;
mod redirect;

pub use deps::{
    can_run_as_root, install_progress, install_script, missing_dependencies, start_install,
    terminal_command, Dependency, InstallError, InstallProgress, PackageManager,
};
use proxyfilter_core::EngineMode;
pub use redirect::{
    bundled_system_extension, cgroup2_root, find_in_path, find_iproute2, find_system_tool,
};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Normalized host operating-system family and version summary.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HostEnvironment {
    #[serde(deserialize_with = "crate::leaked")]
    pub os_family: crate::Word,
    #[serde(deserialize_with = "crate::leaked")]
    pub arch: crate::Word,
    pub os_version: String,
    pub windows_build: Option<u32>,
    pub is_elevated: bool,
    /// True when the process actually runs as root (`geteuid() == 0` on Unix)
    /// or Administrator (on Windows). Remains `false` for non-root Linux
    /// processes that only possess `CAP_NET_ADMIN`.
    #[serde(default)]
    pub is_root: bool,
    pub secure_boot: Option<bool>,
    pub hvci_enabled: Option<bool>,
    pub test_signing: Option<bool>,
    pub wintun_dll: Option<PathBuf>,
    pub windivert_dll: Option<PathBuf>,
    pub windivert_sys: Option<PathBuf>,
    pub linux_tun_device: bool,
    pub linux_btf: bool,
    /// Set by the host when drivers are embedded in its binary so remote/wasm
    /// views (such as the Web console) reflect real host readiness.
    #[serde(default)]
    pub embedded_drivers: bool,
}

impl HostEnvironment {
    /// What the web console's page assumes while the server cannot be asked.
    #[cfg(target_arch = "wasm32")]
    pub(crate) fn unknown() -> Self {
        Self {
            os_family: "",
            arch: "",
            os_version: String::new(),
            windows_build: None,
            is_elevated: false,
            is_root: false,
            secure_boot: None,
            hvci_enabled: None,
            test_signing: None,
            wintun_dll: None,
            windivert_dll: None,
            windivert_sys: None,
            linux_tun_device: false,
            linux_btf: false,
            embedded_drivers: false,
        }
    }

    /// Whether a usable Wintun DLL is discoverable or embedded in this build.
    ///
    /// This is a readiness-only check: an embedded payload is described by the
    /// compiled-in manifest and is not materialized on disk here.
    pub fn has_wintun(&self) -> bool {
        self.wintun_dll.is_some() || self.embedded_drivers || cfg!(proxyfilter_embedded_drivers)
    }

    /// Whether a same-source WinDivert DLL/kernel-driver pair is available.
    ///
    /// Both files must be discoverable on disk in the same directory or both
    /// present in the compiled-in embedded manifest. This is readiness-only and
    /// never creates files.
    pub fn has_windivert(&self) -> bool {
        let disk_pair = match (&self.windivert_dll, &self.windivert_sys) {
            (Some(dll), Some(sys)) => dll.parent() == sys.parent(),
            _ => false,
        };
        disk_pair || self.embedded_drivers || cfg!(proxyfilter_embedded_drivers)
    }
}

/// Concrete runtime readiness for a given engine mode on this exact machine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ReadinessLevel {
    Ready,
    NeedsElevation,
    MissingDriver,
    /// A required operating system tool, device, or app extension is missing.
    MissingComponent,
    BlockedByPolicy,
    UnsupportedOs,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EngineReadiness {
    pub mode: EngineMode,
    pub level: ReadinessLevel,
    pub reason: String,
    pub search_hint: Option<String>,
}

#[cfg(target_arch = "wasm32")]
impl EngineReadiness {
    pub(crate) fn unknown() -> Self {
        Self {
            mode: EngineMode::MixedInbound,
            level: ReadinessLevel::UnsupportedOs,
            reason: String::new(),
            search_hint: None,
        }
    }
}

/// Architecture subdirectory name matching WireGuard Wintun / WinDivert distributions.
pub fn driver_arch_dir() -> &'static str {
    match std::env::consts::ARCH {
        "x86_64" => "amd64",
        "aarch64" => "arm64",
        "x86" => "x86",
        other => other,
    }
}

/// Ordered candidate directories searched when dynamically loading optional signed
/// Windows runtime drivers (`wintun.dll`, `WinDivert.dll` / `WinDivert64.sys`).
pub fn driver_search_dirs(extra_data_dir: Option<&Path>) -> Vec<PathBuf> {
    let arch = driver_arch_dir();
    let mut dirs = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(parent) = exe.parent() {
            dirs.push(parent.to_path_buf());
            dirs.push(parent.join("drivers").join(arch));
            dirs.push(parent.join("drivers"));
        }
    }
    if let Some(data_dir) = extra_data_dir {
        dirs.push(data_dir.join("drivers").join(arch));
        dirs.push(data_dir.join("drivers"));
    } else if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        let base = PathBuf::from(local).join("ProxyFilterGUI").join("drivers");
        dirs.push(base.join(arch));
        dirs.push(base);
    }
    dirs
}

/// Find the first existing file matching `filename` in candidate directories.
pub fn locate_runtime_binary(filename: &str, extra_data_dir: Option<&Path>) -> Option<PathBuf> {
    for dir in driver_search_dirs(extra_data_dir) {
        let candidate = dir.join(filename);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    #[cfg(windows)]
    if filename.eq_ignore_ascii_case("wintun.dll") {
        if let Some(root) = std::env::var_os("SystemRoot") {
            let sys32 = PathBuf::from(root).join("System32").join("wintun.dll");
            if sys32.is_file() {
                return Some(sys32);
            }
        }
    }
    None
}

/// Expected WinDivert kernel driver filename for this architecture.
pub fn windivert_sys_name() -> &'static str {
    match std::env::consts::ARCH {
        "x86" => "WinDivert32.sys",
        _ => "WinDivert64.sys",
    }
}

/// Combined host probe, engine readiness evaluations (current and elevated),
/// and missing dependency list collected in a single pass.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HostCompat {
    pub env: HostEnvironment,
    pub readiness: Vec<EngineReadiness>,
    pub elevated_readiness: Vec<EngineReadiness>,
    pub missing_deps: Vec<Dependency>,
}

/// Every `EngineMode` variant evaluated by [`probe_host_compat`].
#[cfg(not(target_arch = "wasm32"))]
const ALL_ENGINE_MODES: [EngineMode; 10] = [
    EngineMode::Tun,
    EngineMode::WinDivert,
    EngineMode::WfpFirewall,
    EngineMode::MixedInbound,
    EngineMode::NftRedirect,
    EngineMode::EbpfRedirect,
    EngineMode::PfRedirect,
    EngineMode::NetworkExtension,
    EngineMode::NdisFilter,
    EngineMode::Gateway,
];

/// Probe the host once and evaluate readiness for every engine mode (current
/// privilege level and simulated elevation) plus missing Linux dependencies.
#[cfg(not(target_arch = "wasm32"))]
pub fn probe_host_compat(extra_data_dir: Option<&Path>) -> HostCompat {
    let env = probe_host(extra_data_dir);
    let mut admin = env.clone();
    admin.is_elevated = true;
    admin.is_root = true;
    let readiness = ALL_ENGINE_MODES
        .into_iter()
        .map(|mode| assess_engine(mode, &env))
        .collect();
    let elevated_readiness = ALL_ENGINE_MODES
        .into_iter()
        .map(|mode| assess_engine(mode, &admin))
        .collect();
    let missing_deps = missing_dependencies(&env);
    HostCompat {
        env,
        readiness,
        elevated_readiness,
        missing_deps,
    }
}

/// Probe current host OS version, architecture, privilege, security policy and drivers.
pub fn probe_host(extra_data_dir: Option<&Path>) -> HostEnvironment {
    #[cfg(windows)]
    {
        windows_probe::probe(extra_data_dir)
    }
    #[cfg(target_os = "linux")]
    {
        let _ = extra_data_dir;
        linux_probe::probe()
    }
    #[cfg(target_os = "macos")]
    {
        let _ = extra_data_dir;
        macos_probe::probe()
    }
    #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
    {
        let _ = extra_data_dir;
        HostEnvironment {
            os_family: std::env::consts::OS,
            arch: std::env::consts::ARCH,
            os_version: std::env::consts::OS.to_owned(),
            windows_build: None,
            is_elevated: false,
            is_root: false,
            secure_boot: None,
            hvci_enabled: None,
            test_signing: None,
            wintun_dll: None,
            windivert_dll: None,
            windivert_sys: None,
            linux_tun_device: false,
            linux_btf: false,
            embedded_drivers: false,
        }
    }
}

/// Evaluate exact runtime readiness for a single engine mode on the probed host.
pub fn assess_engine(mode: EngineMode, env: &HostEnvironment) -> EngineReadiness {
    if let Some(readiness) = redirect::assess(mode, env) {
        return readiness;
    }
    let arch_dir = driver_arch_dir();
    match mode {
        EngineMode::MixedInbound => EngineReadiness {
            mode,
            level: ReadinessLevel::Ready,
            reason: "Loopback HTTP/SOCKS5 mixed listener and OS system proxy ready".to_owned(),
            search_hint: None,
        },
        EngineMode::WfpFirewall => {
            if env.os_family != "windows" {
                return EngineReadiness {
                    mode,
                    level: ReadinessLevel::UnsupportedOs,
                    reason: "WFP Firewall is Windows-only".to_owned(),
                    search_hint: None,
                };
            }
            if !env.is_elevated {
                return EngineReadiness {
                    mode,
                    level: ReadinessLevel::NeedsElevation,
                    reason: "Requires Administrator privileges to open Windows BFE dynamic session"
                        .to_owned(),
                    search_hint: None,
                };
            }
            EngineReadiness {
                mode,
                level: ReadinessLevel::Ready,
                reason: "Zero-driver Windows BFE dynamic firewall ready (Secure Boot & HVCI safe)"
                    .to_owned(),
                search_hint: None,
            }
        }
        EngineMode::Tun => match env.os_family {
            "windows" => {
                if !env.is_elevated {
                    EngineReadiness {
                        mode,
                        level: ReadinessLevel::NeedsElevation,
                        reason:
                            "Requires Administrator privileges to create Wintun adapter and routes"
                                .to_owned(),
                        search_hint: Some(format!("drivers/{arch_dir}/wintun.dll")),
                    }
                } else if !env.has_wintun() {
                    EngineReadiness {
                        mode,
                        level: ReadinessLevel::MissingDriver,
                        reason: format!(
                            "Place WHQL-signed wintun.dll ({arch_dir}) in drivers/{arch_dir}/"
                        ),
                        search_hint: Some(format!("drivers/{arch_dir}/wintun.dll")),
                    }
                } else {
                    EngineReadiness {
                        mode,
                        level: ReadinessLevel::Ready,
                        reason: "Wintun DLL detected; L3 smoltcp TUN engine ready".to_owned(),
                        search_hint: None,
                    }
                }
            }
            "linux" => {
                if !env.linux_tun_device {
                    EngineReadiness {
                        mode,
                        level: ReadinessLevel::MissingComponent,
                        reason: "/dev/net/tun is unavailable (load tun kernel module)".to_owned(),
                        search_hint: Some("/dev/net/tun".to_owned()),
                    }
                } else if find_iproute2().is_none() {
                    EngineReadiness {
                        mode,
                        level: ReadinessLevel::MissingComponent,
                        reason: "Install iproute2 to use policy routes".to_owned(),
                        search_hint: Some("iproute2".to_owned()),
                    }
                } else if !env.is_elevated {
                    EngineReadiness {
                        mode,
                        level: ReadinessLevel::NeedsElevation,
                        reason: "Requires root or CAP_NET_ADMIN for /dev/net/tun and policy routes"
                            .to_owned(),
                        search_hint: None,
                    }
                } else {
                    EngineReadiness {
                        mode,
                        level: ReadinessLevel::Ready,
                        reason: "Linux /dev/net/tun + smoltcp TUN engine ready".to_owned(),
                        search_hint: None,
                    }
                }
            }
            "macos" => {
                if !env.is_elevated {
                    EngineReadiness {
                        mode,
                        level: ReadinessLevel::NeedsElevation,
                        reason: "Requires root privileges to open macOS utun device".to_owned(),
                        search_hint: None,
                    }
                } else {
                    EngineReadiness {
                        mode,
                        level: ReadinessLevel::Ready,
                        reason: "macOS utun + smoltcp TUN engine ready".to_owned(),
                        search_hint: None,
                    }
                }
            }
            _ => EngineReadiness {
                mode,
                level: ReadinessLevel::UnsupportedOs,
                reason: "TUN backend is unsupported on this OS".to_owned(),
                search_hint: None,
            },
        },
        EngineMode::WinDivert => {
            if env.os_family != "windows" {
                return EngineReadiness {
                    mode,
                    level: ReadinessLevel::UnsupportedOs,
                    reason: "WinDivert is Windows-only".to_owned(),
                    search_hint: None,
                };
            }
            if env.arch == "aarch64" {
                return EngineReadiness {
                    mode,
                    level: ReadinessLevel::BlockedByPolicy,
                    reason: "No official WHQL-signed WinDivert ARM64 driver; use Wintun TUN (L5) or WFP Firewall (L7) on Windows ARM64".to_owned(),
                    search_hint: None,
                };
            }
            if !env.is_elevated {
                return EngineReadiness {
                    mode,
                    level: ReadinessLevel::NeedsElevation,
                    reason: "Requires Administrator privileges to load WinDivert kernel driver"
                        .to_owned(),
                    search_hint: Some(format!("drivers/{arch_dir}/WinDivert.dll")),
                };
            }
            if !env.has_windivert() {
                return EngineReadiness {
                    mode,
                    level: ReadinessLevel::MissingDriver,
                    reason: format!(
                        "Place official WinDivert.dll and {} in drivers/{arch_dir}/",
                        windivert_sys_name()
                    ),
                    search_hint: Some(format!("drivers/{arch_dir}/WinDivert.dll")),
                };
            }
            EngineReadiness {
                mode,
                level: ReadinessLevel::Ready,
                reason: "WinDivert 2.2 runtime and driver detected; ready".to_owned(),
                search_hint: None,
            }
        }
        EngineMode::NdisFilter => {
            let (level, reason, hint) = if env.os_family != "windows" {
                (
                    ReadinessLevel::UnsupportedOs,
                    "WinpkFilter is Windows-only",
                    None,
                )
            } else if !env.is_elevated {
                (
                    ReadinessLevel::NeedsElevation,
                    "Requires Administrator privileges to filter packets",
                    None,
                )
            } else if !crate::ndis_engine::driver_installed()
                && crate::ndis_engine::installer_bundled()
            {
                (
                    ReadinessLevel::Ready,
                    "NT KERNEL's WinpkFilter driver is installed on first start",
                    None,
                )
            } else if !crate::ndis_engine::driver_installed() {
                (
                    ReadinessLevel::MissingDriver,
                    "Install the official Windows Packet Filter driver (WinpkFilter, free for non-commercial use)",
                    Some(crate::ndis_engine::DRIVER_DOWNLOAD),
                )
            } else {
                (
                    ReadinessLevel::Ready,
                    "WinpkFilter driver detected; ready",
                    None,
                )
            };
            EngineReadiness {
                mode,
                level,
                reason: reason.to_owned(),
                search_hint: hint.map(str::to_owned),
            }
        }
        EngineMode::NftRedirect
        | EngineMode::EbpfRedirect
        | EngineMode::PfRedirect
        | EngineMode::NetworkExtension
        | EngineMode::Gateway => unreachable!("handled by redirect::assess"),
    }
}

/// Format a human-readable Windows marketing version from `(major, minor, build)`.
pub fn format_windows_version(major: u32, minor: u32, build: u32) -> String {
    match (major, minor, build) {
        (10, 0, b) if b >= 26100 => format!("Windows 11 24H2+ (Build {b})"),
        (10, 0, b) if b >= 22631 => format!("Windows 11 23H2 (Build {b})"),
        (10, 0, b) if b >= 22621 => format!("Windows 11 22H2 (Build {b})"),
        (10, 0, b) if b >= 22000 => format!("Windows 11 21H2 (Build {b})"),
        (10, 0, b) => format!("Windows 10 (Build {b})"),
        (6, 3, b) => format!("Windows 8.1 (Build {b})"),
        (6, 2, b) => format!("Windows 8 (Build {b})"),
        (6, 1, b) => format!("Windows 7 (Build {b})"),
        _ => format!("Windows {major}.{minor} (Build {build})"),
    }
}

#[cfg(windows)]
mod windows_probe {
    use super::*;
    use crate::platform::is_process_elevated;
    use std::mem::size_of;
    use windows::core::{s, w};
    use windows::Win32::Foundation::ERROR_SUCCESS;
    use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
    use windows::Win32::System::Registry::{
        RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD, RRF_RT_REG_SZ,
    };

    #[repr(C)]
    struct RtlOsVersionInfoW {
        dw_os_version_info_size: u32,
        dw_major_version: u32,
        dw_minor_version: u32,
        dw_build_number: u32,
        dw_platform_id: u32,
        sz_csd_version: [u16; 128],
    }

    type RtlGetVersionFn = unsafe extern "system" fn(*mut RtlOsVersionInfoW) -> i32;

    fn real_version() -> (u32, u32, u32) {
        unsafe {
            let Ok(ntdll) = GetModuleHandleW(w!("ntdll.dll")) else {
                return (10, 0, 0);
            };
            let Some(sym) = GetProcAddress(ntdll, s!("RtlGetVersion")) else {
                return (10, 0, 0);
            };
            let func: RtlGetVersionFn = std::mem::transmute(sym);
            let mut info = RtlOsVersionInfoW {
                dw_os_version_info_size: size_of::<RtlOsVersionInfoW>() as u32,
                dw_major_version: 0,
                dw_minor_version: 0,
                dw_build_number: 0,
                dw_platform_id: 0,
                sz_csd_version: [0; 128],
            };
            if func(&mut info) == 0 {
                (
                    info.dw_major_version,
                    info.dw_minor_version,
                    info.dw_build_number,
                )
            } else {
                (10, 0, 0)
            }
        }
    }

    fn read_hklm_dword(subkey: windows::core::PCWSTR, value: windows::core::PCWSTR) -> Option<u32> {
        let mut data = 0u32;
        let mut size = size_of::<u32>() as u32;
        let status = unsafe {
            RegGetValueW(
                HKEY_LOCAL_MACHINE,
                subkey,
                value,
                RRF_RT_REG_DWORD,
                None,
                Some(std::ptr::addr_of_mut!(data).cast()),
                Some(&mut size),
            )
        };
        (status == ERROR_SUCCESS && size == size_of::<u32>() as u32).then_some(data)
    }

    fn read_hklm_string(
        subkey: windows::core::PCWSTR,
        value: windows::core::PCWSTR,
    ) -> Option<String> {
        let mut size = 0u32;
        let probe = unsafe {
            RegGetValueW(
                HKEY_LOCAL_MACHINE,
                subkey,
                value,
                RRF_RT_REG_SZ,
                None,
                None,
                Some(&mut size),
            )
        };
        if probe != ERROR_SUCCESS || size == 0 {
            return None;
        }
        let mut buf = vec![0u16; (size as usize).div_ceil(2)];
        let status = unsafe {
            RegGetValueW(
                HKEY_LOCAL_MACHINE,
                subkey,
                value,
                RRF_RT_REG_SZ,
                None,
                Some(buf.as_mut_ptr().cast()),
                Some(&mut size),
            )
        };
        if status != ERROR_SUCCESS {
            return None;
        }
        let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        Some(String::from_utf16_lossy(&buf[..end]))
    }

    pub(super) fn probe(extra_data_dir: Option<&Path>) -> HostEnvironment {
        let (major, minor, build) = real_version();
        let is_elevated = is_process_elevated();
        let secure_boot = read_hklm_dword(
            w!("SYSTEM\\CurrentControlSet\\Control\\SecureBoot\\State"),
            w!("UEFISecureBootEnabled"),
        )
        .map(|v| v != 0);
        let hvci_enabled = read_hklm_dword(
            w!("SYSTEM\\CurrentControlSet\\Control\\DeviceGuard\\Scenarios\\HypervisorEnforcedCodeIntegrity"),
            w!("Enabled"),
        )
        .map(|v| v != 0);
        let test_signing = read_hklm_string(
            w!("SYSTEM\\CurrentControlSet\\Control"),
            w!("SystemStartOptions"),
        )
        .map(|opts| {
            opts.split_whitespace()
                .any(|tok| tok.eq_ignore_ascii_case("TESTSIGNING"))
        });

        HostEnvironment {
            os_family: "windows",
            arch: std::env::consts::ARCH,
            os_version: format_windows_version(major, minor, build),
            windows_build: (build > 0).then_some(build),
            is_elevated,
            is_root: is_elevated,
            secure_boot,
            hvci_enabled,
            test_signing,
            wintun_dll: locate_runtime_binary("wintun.dll", extra_data_dir),
            windivert_dll: locate_runtime_binary("WinDivert.dll", extra_data_dir),
            windivert_sys: locate_runtime_binary(windivert_sys_name(), extra_data_dir),
            linux_tun_device: false,
            linux_btf: false,
            embedded_drivers: cfg!(proxyfilter_embedded_drivers),
        }
    }
}

#[cfg(target_os = "linux")]
mod linux_probe {
    use super::*;

    fn has_cap_net_admin(status_text: &str) -> bool {
        status_text
            .lines()
            .find_map(|line| {
                let hex = line.strip_prefix("CapEff:")?.trim();
                u64::from_str_radix(hex, 16).ok()
            })
            .is_some_and(|mask| (mask & (1u64 << 12)) != 0)
    }

    pub(super) fn probe() -> HostEnvironment {
        let release = std::fs::read_to_string("/proc/sys/kernel/osrelease")
            .map(|s| s.trim().to_owned())
            .unwrap_or_else(|_| "Linux".to_owned());
        let is_root = unsafe { libc::geteuid() == 0 };
        let is_elevated = is_root
            || std::fs::read_to_string("/proc/self/status")
                .is_ok_and(|text| has_cap_net_admin(&text));
        HostEnvironment {
            os_family: "linux",
            arch: std::env::consts::ARCH,
            os_version: format!("Linux {release}"),
            windows_build: None,
            is_elevated,
            is_root,
            secure_boot: None,
            hvci_enabled: None,
            test_signing: None,
            wintun_dll: None,
            windivert_dll: None,
            windivert_sys: None,
            linux_tun_device: Path::new("/dev/net/tun").exists(),
            linux_btf: Path::new("/sys/kernel/btf/vmlinux").exists(),
            embedded_drivers: false,
        }
    }
}

#[cfg(target_os = "macos")]
mod macos_probe {
    use super::*;

    pub(super) fn probe() -> HostEnvironment {
        let version = find_system_tool("sw_vers")
            .and_then(|bin| {
                std::process::Command::new(bin)
                    .arg("-productVersion")
                    .output()
                    .ok()
            })
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
            .filter(|s| !s.is_empty())
            .map(|v| format!("macOS {v}"))
            .unwrap_or_else(|| "macOS".to_owned());
        let is_root = unsafe { libc::geteuid() == 0 };
        HostEnvironment {
            os_family: "macos",
            arch: std::env::consts::ARCH,
            os_version: version,
            windows_build: None,
            is_elevated: is_root,
            is_root,
            secure_boot: None,
            hvci_enabled: None,
            test_signing: None,
            wintun_dll: None,
            windivert_dll: None,
            windivert_sys: None,
            linux_tun_device: false,
            linux_btf: false,
            embedded_drivers: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn driver_availability_requires_a_same_source_windivert_pair() {
        let mut env = HostEnvironment {
            os_family: "windows",
            arch: "x86_64",
            os_version: String::new(),
            windows_build: None,
            is_elevated: false,
            is_root: false,
            secure_boot: None,
            hvci_enabled: None,
            test_signing: None,
            wintun_dll: Some(PathBuf::from("app/drivers/wintun.dll")),
            windivert_dll: Some(PathBuf::from("app/drivers/WinDivert.dll")),
            windivert_sys: Some(PathBuf::from("app/drivers/WinDivert64.sys")),
            linux_tun_device: false,
            linux_btf: false,
            embedded_drivers: false,
        };
        assert!(env.has_wintun());
        assert!(env.has_windivert());

        env.windivert_sys = Some(PathBuf::from("other/WinDivert64.sys"));
        #[cfg(not(proxyfilter_embedded_drivers))]
        assert!(
            !env.has_windivert(),
            "different directories must not be paired"
        );
        #[cfg(proxyfilter_embedded_drivers)]
        assert!(env.has_windivert(), "embedded pair remains available");

        env.windivert_sys = None;
        env.windivert_dll = None;
        #[cfg(not(proxyfilter_embedded_drivers))]
        assert!(!env.has_windivert());
        #[cfg(proxyfilter_embedded_drivers)]
        assert!(env.has_windivert(), "embedded pair remains available");

        env.wintun_dll = None;
        #[cfg(not(proxyfilter_embedded_drivers))]
        assert!(!env.has_wintun());
        #[cfg(proxyfilter_embedded_drivers)]
        assert!(env.has_wintun(), "embedded wintun remains available");

        env.embedded_drivers = true;
        assert!(env.has_wintun());
        assert!(env.has_windivert());
    }

    #[test]
    fn windows_marketing_versions_map_accurately_across_generations() {
        assert_eq!(format_windows_version(6, 1, 7601), "Windows 7 (Build 7601)");
        assert_eq!(
            format_windows_version(6, 3, 9600),
            "Windows 8.1 (Build 9600)"
        );
        assert_eq!(
            format_windows_version(10, 0, 19045),
            "Windows 10 (Build 19045)"
        );
        assert_eq!(
            format_windows_version(10, 0, 22631),
            "Windows 11 23H2 (Build 22631)"
        );
        assert_eq!(
            format_windows_version(10, 0, 26100),
            "Windows 11 24H2+ (Build 26100)"
        );
    }

    #[test]
    fn readiness_matrix_enforces_architecture_elevation_and_hvci_rules() {
        let win11_arm = HostEnvironment {
            os_family: "windows",
            arch: "aarch64",
            os_version: "Windows 11 24H2+ (Build 26100)".into(),
            windows_build: Some(26100),
            is_elevated: true,
            is_root: true,
            secure_boot: Some(true),
            hvci_enabled: Some(true),
            test_signing: Some(false),
            wintun_dll: Some(PathBuf::from("wintun.dll")),
            windivert_dll: None,
            windivert_sys: None,
            linux_tun_device: false,
            linux_btf: false,
            embedded_drivers: false,
        };
        assert_eq!(
            assess_engine(EngineMode::WfpFirewall, &win11_arm).level,
            ReadinessLevel::Ready
        );
        assert_eq!(
            assess_engine(EngineMode::Tun, &win11_arm).level,
            ReadinessLevel::Ready
        );
        assert_eq!(
            assess_engine(EngineMode::WinDivert, &win11_arm).level,
            ReadinessLevel::BlockedByPolicy
        );

        let win11_x64_std = HostEnvironment {
            arch: "x86_64",
            is_elevated: false,
            is_root: false,
            wintun_dll: None,
            ..win11_arm
        };
        assert_eq!(
            assess_engine(EngineMode::WfpFirewall, &win11_x64_std).level,
            ReadinessLevel::NeedsElevation
        );
        assert_eq!(
            assess_engine(EngineMode::Tun, &win11_x64_std).level,
            ReadinessLevel::NeedsElevation
        );
        assert_eq!(
            assess_engine(EngineMode::MixedInbound, &win11_x64_std).level,
            ReadinessLevel::Ready
        );

        let win11_x64_hvci = HostEnvironment {
            os_family: "windows",
            arch: "x86_64",
            os_version: "Windows 11 26H2 (Build 26300)".into(),
            windows_build: Some(26300),
            is_elevated: true,
            is_root: true,
            secure_boot: Some(true),
            hvci_enabled: Some(true),
            test_signing: Some(false),
            wintun_dll: None,
            windivert_dll: Some(PathBuf::from("drivers/amd64/WinDivert.dll")),
            windivert_sys: Some(PathBuf::from("drivers/amd64/WinDivert64.sys")),
            linux_tun_device: false,
            linux_btf: false,
            embedded_drivers: false,
        };
        assert_eq!(
            assess_engine(EngineMode::WinDivert, &win11_x64_hvci).level,
            ReadinessLevel::Ready
        );
    }

    /// In an embed-enabled Windows x64 build, readiness is based on compiled-in
    /// bytes rather than files on disk. This test never materializes a driver.
    #[cfg(windows)]
    #[test]
    fn embedded_payloads_satisfy_driver_readiness_without_files_on_disk() {
        let env = HostEnvironment {
            os_family: "windows",
            arch: "x86_64",
            os_version: String::new(),
            windows_build: Some(26100),
            is_elevated: true,
            is_root: true,
            secure_boot: Some(false),
            hvci_enabled: Some(false),
            test_signing: Some(false),
            wintun_dll: None,
            windivert_dll: None,
            windivert_sys: None,
            linux_tun_device: false,
            linux_btf: false,
            embedded_drivers: false,
        };
        #[cfg(proxyfilter_embedded_drivers)]
        {
            assert_eq!(
                assess_engine(EngineMode::Tun, &env).level,
                ReadinessLevel::Ready
            );
            // HVCI alone is not proof that Windows will refuse this driver.
            assert_eq!(
                assess_engine(EngineMode::WinDivert, &env).level,
                ReadinessLevel::Ready
            );
        }
        #[cfg(not(proxyfilter_embedded_drivers))]
        {
            assert_eq!(
                assess_engine(EngineMode::Tun, &env).level,
                ReadinessLevel::MissingDriver
            );
            assert_eq!(
                assess_engine(EngineMode::WinDivert, &env).level,
                ReadinessLevel::MissingDriver
            );
        }
    }

    #[test]
    fn host_environment_deserializes_legacy_json_with_is_root_defaulting_false() {
        let legacy = serde_json::json!({
            "os_family": "linux",
            "arch": "x86_64",
            "os_version": "Linux 6.8",
            "windows_build": null,
            "is_elevated": true,
            "secure_boot": null,
            "hvci_enabled": null,
            "test_signing": null,
            "wintun_dll": null,
            "windivert_dll": null,
            "windivert_sys": null,
            "linux_tun_device": true,
            "linux_btf": true
        });
        let env: HostEnvironment = serde_json::from_value(legacy).unwrap();
        assert!(env.is_elevated);
        assert!(!env.is_root);
        assert!(!env.embedded_drivers);
    }
}
