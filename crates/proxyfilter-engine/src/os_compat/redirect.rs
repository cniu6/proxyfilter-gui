//! Readiness of the per-app redirect engines (no injection into apps).

use super::{EngineReadiness, HostEnvironment, ReadinessLevel};
use proxyfilter_core::EngineMode;
use std::path::{Path, PathBuf};

/// File name of the WFP connect-redirect callout driver.
pub const WFP_REDIRECT_DRIVER: &str = "proxyfilter_redirect.sys";

fn result(
    mode: EngineMode,
    level: ReadinessLevel,
    reason: &str,
    hint: Option<&str>,
) -> EngineReadiness {
    EngineReadiness {
        mode,
        level,
        reason: reason.to_owned(),
        search_hint: hint.map(ToOwned::to_owned),
    }
}

/// `Some` when `mode` is one of the redirect engines.
pub(super) fn assess(mode: EngineMode, env: &HostEnvironment) -> Option<EngineReadiness> {
    let (os, name) = match mode {
        EngineMode::NftRedirect => ("linux", "nftables redirect"),
        EngineMode::EbpfRedirect => ("linux", "eBPF connect hooks"),
        EngineMode::PfRedirect => ("macos", "pf redirect"),
        EngineMode::NetworkExtension => ("macos", "Network Extension"),
        EngineMode::WfpCalloutRedirect => ("windows", "WFP connect redirect"),
        EngineMode::ProcessHook => ("windows", "Process injection"),
        EngineMode::Gateway => ("linux", "LAN gateway"),
        _ => return None,
    };
    let hook_on_linux = mode == EngineMode::ProcessHook && env.os_family == "linux";
    if env.os_family != os && !hook_on_linux {
        let os = match mode {
            EngineMode::ProcessHook => "windows and linux",
            _ => os,
        };
        let reason = format!("{name} is only available on {os}");
        return Some(result(mode, ReadinessLevel::UnsupportedOs, &reason, None));
    }
    // The Network Extension runs as root itself; the app only needs the user's approval.
    // Injection only needs the right to open the user's own programs.
    let unprivileged = matches!(mode, EngineMode::NetworkExtension | EngineMode::ProcessHook);
    if !unprivileged && !env.is_elevated {
        let reason = format!("{name} needs administrator or root privileges");
        return Some(result(mode, ReadinessLevel::NeedsElevation, &reason, None));
    }
    Some(match mode {
        EngineMode::NftRedirect | EngineMode::Gateway if find_iproute2().is_none() => result(
            mode,
            ReadinessLevel::MissingComponent,
            "Install iproute2 to use policy routes",
            Some("iproute2"),
        ),
        EngineMode::NftRedirect | EngineMode::Gateway if find_in_path("nft").is_none() => result(
            mode,
            ReadinessLevel::MissingComponent,
            "The nft command is missing; install the nftables package",
            Some("nft"),
        ),
        EngineMode::EbpfRedirect if cgroup2_root().is_none() => result(
            mode,
            ReadinessLevel::MissingComponent,
            "No cgroup v2 mount found; eBPF connect hooks attach to cgroup v2",
            Some("cgroup v2"),
        ),
        #[cfg(target_os = "linux")]
        EngineMode::EbpfRedirect if crate::redirect::ebpf::missing_kernel().is_some() => {
            let needed = crate::redirect::ebpf::missing_kernel();
            result(
                mode,
                ReadinessLevel::MissingComponent,
                "This kernel is too old for the eBPF connect hooks",
                needed,
            )
        }
        EngineMode::PfRedirect if !Path::new("/sbin/pfctl").is_file() => result(
            mode,
            ReadinessLevel::MissingComponent,
            "/sbin/pfctl is missing",
            Some("/sbin/pfctl"),
        ),
        EngineMode::NetworkExtension if bundled_system_extension().is_none() => result(
            mode,
            ReadinessLevel::MissingComponent,
            "The signed ProxyFilter system extension is not in the app bundle; see macos/NetworkExtension/README.md",
            Some("Network Extension"),
        ),
        EngineMode::WfpCalloutRedirect
            if super::locate_runtime_binary(WFP_REDIRECT_DRIVER, None).is_none() =>
        {
            let hint = format!("drivers/{}/{WFP_REDIRECT_DRIVER}", super::driver_arch_dir());
            result(
                mode,
                ReadinessLevel::MissingDriver,
                "Place the signed proxyfilter_redirect.sys and its .inf/.cat next to the app; see windows/wfp-redirect/README.md",
                Some(&hint),
            )
        }
        #[cfg(target_os = "linux")]
        EngineMode::ProcessHook if !crate::redirect::inject::preload::available() => result(
            mode,
            ReadinessLevel::MissingComponent,
            "libproxyfilter_hook.so is missing; use a packaged build or place it next to the app",
            Some("libproxyfilter_hook.so"),
        ),
        EngineMode::ProcessHook if env.os_family == "windows" && env.arch == "aarch64" => result(
            mode,
            ReadinessLevel::BlockedByPolicy,
            "Process injection is built for x64 and x86 Windows only; use TUN on ARM64",
            None,
        ),
        #[cfg(windows)]
        EngineMode::ProcessHook if !crate::redirect::inject::library::available(native()) => result(
            mode,
            ReadinessLevel::MissingComponent,
            "proxyfilter_hook.dll is missing; use a packaged build or place it under hook\\<arch>\\ next to the app",
            Some("proxyfilter_hook.dll"),
        ),
        _ => result(mode, ReadinessLevel::Ready, &format!("{name} ready"), None),
    })
}

#[cfg(windows)]
fn native() -> u16 {
    if cfg!(target_pointer_width = "64") {
        crate::redirect::inject::pe::X64
    } else {
        crate::redirect::inject::pe::X86
    }
}

/// First match of `bin` on `PATH`, plus the sbin directories root shells use.
pub fn find_in_path(bin: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&path)
        .filter(|dir| dir.is_absolute())
        .chain(["/usr/sbin", "/sbin", "/usr/bin"].map(PathBuf::from))
        .map(|dir| dir.join(bin))
        .find(|p| {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                p.metadata()
                    .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
            }
            #[cfg(not(unix))]
            p.is_file()
        })
}

/// `ip` from iproute2. BusyBox ships its own `ip`, which has none of the
/// policy-rule options the engines use, so it does not count.
pub fn find_iproute2() -> Option<PathBuf> {
    find_in_path("ip").filter(|path| !is_busybox(path))
}

fn is_busybox(path: &std::path::Path) -> bool {
    std::fs::canonicalize(path)
        .is_ok_and(|real| real.file_name().is_some_and(|name| name == "busybox"))
}

/// Where the cgroup v2 hierarchy is mounted (unified or hybrid layout).
pub fn cgroup2_root() -> Option<PathBuf> {
    let mounts = std::fs::read_to_string("/proc/self/mounts").unwrap_or_default();
    mounts
        .lines()
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            let point = fields.nth(1)?;
            (fields.next()? == "cgroup2").then(|| PathBuf::from(point.replace("\\040", " ")))
        })
        .chain(["/sys/fs/cgroup", "/sys/fs/cgroup/unified"].map(PathBuf::from))
        .find(|p| p.join("cgroup.procs").is_file())
}

/// The `.systemextension` bundle inside the running `.app`, if any.
pub fn bundled_system_extension() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe
        .parent()?
        .parent()?
        .join("Library")
        .join("SystemExtensions");
    std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .find(|p| p.extension().is_some_and(|x| x == "systemextension"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(os: &'static str, elevated: bool) -> HostEnvironment {
        HostEnvironment {
            os_family: os,
            arch: "x86_64",
            os_version: String::new(),
            windows_build: None,
            is_elevated: elevated,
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

    #[test]
    fn each_redirect_engine_is_scoped_to_its_os_and_needs_privilege() {
        for (mode, os) in [
            (EngineMode::NftRedirect, "linux"),
            (EngineMode::EbpfRedirect, "linux"),
            (EngineMode::PfRedirect, "macos"),
            (EngineMode::WfpCalloutRedirect, "windows"),
        ] {
            let other = if os == "linux" { "windows" } else { "linux" };
            assert_eq!(
                assess(mode, &env(other, true)).unwrap().level,
                ReadinessLevel::UnsupportedOs
            );
            assert_eq!(
                assess(mode, &env(os, false)).unwrap().level,
                ReadinessLevel::NeedsElevation
            );
        }
        assert!(assess(EngineMode::Tun, &env("linux", true)).is_none());
    }

    #[test]
    fn unix_requirements_do_not_request_windows_drivers() {
        let ext = assess(EngineMode::NetworkExtension, &env("macos", false)).unwrap();
        assert_eq!(ext.level, ReadinessLevel::MissingComponent);
        let tun = super::super::assess_engine(EngineMode::Tun, &env("linux", true));
        assert_eq!(tun.level, ReadinessLevel::MissingComponent);
        assert_eq!(tun.search_hint.as_deref(), Some("/dev/net/tun"));
    }
}
