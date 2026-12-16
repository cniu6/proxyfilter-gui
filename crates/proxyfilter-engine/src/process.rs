use proxyfilter_core::same_program;
use serde::{Deserialize, Serialize};
use std::net::SocketAddr;

#[cfg(target_os = "linux")]
pub(crate) mod linux_procfs;
#[cfg(any(target_os = "macos", test))]
pub(crate) mod macos_libproc;
pub mod snapshot;
#[cfg(windows)]
mod windows_peer;
#[cfg(windows)]
mod windows_udp;

pub use snapshot::{build_app_snapshot, capture_app_snapshot, AppPortEntry, AppProcessSnapshot};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunningProcessInfo {
    pub pid: u32,
    pub name: String,
    pub path: String,
    pub is_proxy_core: bool,
}

const KNOWN_PROXY_CORES: &[&str] = &[
    "xray.exe",
    "v2ray.exe",
    "v2rayn.exe",
    "sing-box.exe",
    "mihomo.exe",
    "clash.exe",
    "clash-meta.exe",
    "clash-verge.exe",
    "clash-verge-service.exe",
    "clash-nyanpasu.exe",
    "flclash.exe",
    "ss-local.exe",
    "naive.exe",
    "dnscrypt-proxy.exe",
];

/// Executable basenames the loop guard already knows as proxy cores. Read-only
/// hint for pickers and templates; it never authorizes or blocks traffic.
pub fn known_proxy_cores() -> &'static [&'static str] {
    KNOWN_PROXY_CORES
}

/// Current Windows working set in KiB, or zero if unavailable.
pub fn current_process_rss_kb() -> u64 {
    #[cfg(target_os = "windows")]
    {
        use windows::Win32::System::ProcessStatus::{
            GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS,
        };
        use windows::Win32::System::Threading::GetCurrentProcess;

        let mut counters = PROCESS_MEMORY_COUNTERS::default();
        let cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
        let ok = unsafe { GetProcessMemoryInfo(GetCurrentProcess(), &mut counters, cb) };
        if ok.is_ok() {
            return (counters.WorkingSetSize / 1024) as u64;
        }
    }
    0
}

/// Identify the client side of an accepted loopback TCP connection, if readable.
/// This takes a synchronous kernel snapshot. Call it on a blocking worker.
/// Unknown peers must never be treated as a trusted process.
pub fn lookup_tcp_peer(peer: SocketAddr, listener: SocketAddr) -> Option<RunningProcessInfo> {
    let peer = SocketAddr::new(peer.ip().to_canonical(), peer.port());
    let listener = SocketAddr::new(listener.ip().to_canonical(), listener.port());
    if !peer.ip().is_loopback()
        || !listener.ip().is_loopback()
        || peer.is_ipv4() != listener.is_ipv4()
        || peer.port() == 0
        || listener.port() == 0
        || peer == listener
    {
        return None;
    }
    #[cfg(windows)]
    {
        windows_peer::lookup(peer, listener)
    }
    #[cfg(target_os = "linux")]
    {
        linux_procfs::tcp_owner(std::path::Path::new("/proc"), peer, listener)
    }
    #[cfg(target_os = "macos")]
    {
        // libproc matches the exact tuple; keep the loopback attribution the
        // Mixed listener had before the Windows table split.
        macos_libproc::tcp_owner(peer, listener)
    }
    #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
    {
        None
    }
}

/// Identify the process owning the TCP socket `local` → `remote`, such as an
/// application connection captured on a TUN adapter or WinDivert hook. Takes a
/// synchronous kernel snapshot. Unknown owners must never be treated as trusted.
pub fn lookup_tcp_owner(local: SocketAddr, remote: SocketAddr) -> Option<RunningProcessInfo> {
    let local = SocketAddr::new(local.ip().to_canonical(), local.port());
    let remote = SocketAddr::new(remote.ip().to_canonical(), remote.port());
    if local.port() == 0
        || remote.port() == 0
        || local.ip().is_unspecified()
        || remote.ip().is_unspecified()
        || local.is_ipv4() != remote.is_ipv4()
    {
        return None;
    }
    #[cfg(windows)]
    {
        windows_peer::lookup_owner(local, remote)
    }
    #[cfg(target_os = "linux")]
    {
        linux_procfs::tcp_owner(std::path::Path::new("/proc"), local, remote)
    }
    #[cfg(target_os = "macos")]
    {
        macos_libproc::tcp_owner(local, remote)
    }
    #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
    {
        None
    }
}

/// Identify the process that sent a UDP datagram from `local` to `remote`,
/// such as one captured on a TUN adapter or WinDivert hook. Prefers a
/// connected socket with that exact tuple where the system reports one (Linux,
/// macOS), then an exact `(ip, port)` bind, then a wildcard bind on the port.
/// Unknown or ambiguous owners must never be guessed.
pub fn lookup_udp_owner(local: SocketAddr, remote: SocketAddr) -> Option<RunningProcessInfo> {
    let local = SocketAddr::new(local.ip().to_canonical(), local.port());
    let remote = SocketAddr::new(remote.ip().to_canonical(), remote.port());
    if local.port() == 0 {
        return None;
    }
    #[cfg(windows)]
    {
        // The Windows UDP table has no remote address to match.
        let _ = remote;
        windows_udp::lookup_udp_owner(local)
    }
    #[cfg(target_os = "linux")]
    {
        linux_procfs::udp_owner(std::path::Path::new("/proc"), local, remote)
    }
    #[cfg(target_os = "macos")]
    {
        macos_libproc::udp_owner(local, remote)
    }
    #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
    {
        let _ = remote;
        None
    }
}

/// Executable metadata for a PID reported by a kernel hook or system extension
/// (eBPF, Network Extension, WFP redirect). A non-empty `path` from the hook
/// is used as is; otherwise the OS is asked.
pub(crate) fn process_by_pid(pid: u32, path: &str) -> Option<RunningProcessInfo> {
    if !path.is_empty() {
        return process_info(pid, path.to_owned());
    }
    #[cfg(windows)]
    {
        windows_peer::query_pid(pid)
    }
    #[cfg(target_os = "linux")]
    {
        linux_procfs::process(std::path::Path::new("/proc"), pid)
    }
    #[cfg(target_os = "macos")]
    {
        macos_libproc::process(pid)
    }
    #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
    {
        None
    }
}

fn process_info(pid: u32, path: String) -> Option<RunningProcessInfo> {
    let name = path.rsplit(['\\', '/']).next()?.to_owned();
    if name.is_empty() || pid == 0 {
        return None;
    }
    let is_proxy_core = KNOWN_PROXY_CORES.iter().any(|k| same_program(&name, k));
    Some(RunningProcessInfo {
        pid,
        name,
        path,
        is_proxy_core,
    })
}

/// List accessible executable paths. On unsupported systems only the current
/// executable is known. Display hints about proxy cores never authorize traffic.
pub fn list_running_processes() -> Vec<RunningProcessInfo> {
    #[cfg(windows)]
    if let Some(processes) = windows_peer::list() {
        return processes;
    }
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    {
        #[cfg(target_os = "linux")]
        let mut processes = linux_procfs::running_processes(std::path::Path::new("/proc"));
        #[cfg(target_os = "macos")]
        let mut processes = macos_libproc::running_processes();
        if !processes.is_empty() {
            processes.sort_by_cached_key(|p| {
                (
                    !p.is_proxy_core,
                    p.name.to_ascii_lowercase(),
                    p.path.to_ascii_lowercase(),
                )
            });
            return processes;
        }
    }
    std::env::current_exe()
        .ok()
        .and_then(|path| {
            process_info(
                std::process::id(),
                path.into_os_string().into_string().ok()?,
            )
        })
        .into_iter()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reject_external_or_unspecified_endpoints() {
        let local = "127.0.0.1:3001".parse().unwrap();
        for other in ["192.0.2.1:443", "0.0.0.0:80", "127.0.0.1:0", "[::1]:1234"] {
            let addr = other.parse().unwrap();
            assert!(lookup_tcp_peer(addr, local).is_none());
            assert!(lookup_tcp_peer(local, addr).is_none());
        }
    }

    #[test]
    fn linux_core_names_without_exe_count_as_proxy_cores() {
        let info = process_info(9, "/usr/local/bin/mihomo".into()).unwrap();
        assert!(info.is_proxy_core);
    }

    #[test]
    fn process_hint_preserves_original_path() {
        let path = r"C:\应用\Xray.EXE";
        let info = process_info(45, path.into()).unwrap();
        assert_eq!(info.name, "Xray.EXE");
        assert!(info.is_proxy_core);
        assert_eq!(info.path, path);
        assert!(process_info(0, path.into()).is_none());
    }

    #[test]
    fn known_proxy_cores_matches_the_detection_list() {
        let cores = known_proxy_cores();
        assert!(!cores.is_empty());
        assert!(cores.iter().all(|name| name.ends_with(".exe")));
        for name in cores {
            let path = format!(r"C:\bin\{name}");
            assert!(
                process_info(7, path).unwrap().is_proxy_core,
                "{name} must flag as a proxy core"
            );
        }
        assert!(
            !process_info(7, r"C:\bin\notepad.exe".into())
                .unwrap()
                .is_proxy_core
        );
    }

    #[test]
    fn owner_lookups_reject_zero_ports_unspecified_and_mismatched_families() {
        let v4 = "198.18.0.1:50000".parse().unwrap();
        let v6 = "[2001:db8::1]:443".parse().unwrap();
        assert!(lookup_tcp_owner(v4, v6).is_none());
        assert!(lookup_tcp_owner("0.0.0.0:50000".parse().unwrap(), v4).is_none());
        assert!(lookup_tcp_owner(v4, "198.18.0.2:0".parse().unwrap()).is_none());
        assert!(lookup_udp_owner("127.0.0.1:0".parse().unwrap(), v4).is_none());
        assert!(lookup_udp_owner("[::1]:0".parse().unwrap(), v6).is_none());
    }

    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    #[test]
    fn live_udp_owner_identifies_ephemeral_loopback_socket() {
        let sock = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        let local = sock.local_addr().unwrap();
        let peer: SocketAddr = "127.0.0.1:9".parse().unwrap();
        let owner = lookup_udp_owner(local, peer).unwrap();
        assert_eq!(owner.pid, std::process::id());
        if let SocketAddr::V4(v4) = local {
            let mapped = SocketAddr::new(v4.ip().to_ipv6_mapped().into(), v4.port());
            assert_eq!(lookup_udp_owner(mapped, peer).unwrap().pid, owner.pid);
        }
    }
}
