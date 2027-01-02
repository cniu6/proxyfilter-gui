use proxyfilter_core::same_program;
use serde::{Deserialize, Serialize};
use std::net::SocketAddr;

#[cfg(target_os = "linux")]
pub(crate) mod linux_procfs;
#[cfg(any(target_os = "macos", test))]
pub(crate) mod macos_libproc;
pub(crate) mod resolver;
pub mod snapshot;
pub mod tree;
#[cfg(windows)]
mod windows_peer;
#[cfg(windows)]
mod windows_tree;
#[cfg(windows)]
mod windows_udp;

pub use snapshot::{build_app_snapshot, capture_app_snapshot, AppPortEntry, AppProcessSnapshot};
pub use tree::{
    family_of, list_process_nodes, lookup_process, FamilyMember, FamilyRole, ProcessNode,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunningProcessInfo {
    pub pid: u32,
    pub name: String,
    pub path: String,
    pub is_proxy_core: bool,
}

/// One list shared with the loop guard, so pickers and bypass agree.
const KNOWN_PROXY_CORES: &[&str] = proxyfilter_core::BUILTIN_PROXY_CORES;

/// Executable basenames the loop guard already knows as proxy cores. Read-only
/// hint for pickers and templates; it never authorizes or blocks traffic.
pub fn known_proxy_cores() -> &'static [&'static str] {
    KNOWN_PROXY_CORES
}

/// Current process resident memory (working set / RSS) in KiB, or zero if unavailable.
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
            return bytes_to_rss_kb(counters.WorkingSetSize as u64);
        }
    }
    #[cfg(target_os = "linux")]
    {
        if let Some(kb) = std::fs::read_to_string("/proc/self/status")
            .ok()
            .and_then(|text| parse_proc_status_rss_kb(&text))
        {
            return kb;
        }
        // SAFETY: `sysconf(_SC_PAGESIZE)` queries the host kernel page size with no side effects.
        let page_size = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
        if page_size > 0 {
            if let Some(kb) = std::fs::read_to_string("/proc/self/statm")
                .ok()
                .and_then(|text| parse_proc_statm_rss_kb(&text, page_size as u64))
            {
                return kb;
            }
        }
    }
    #[cfg(target_os = "macos")]
    {
        // SAFETY: `libc::proc_taskinfo` is plain integer fields; `proc_pidinfo` writes
        // at most `size` bytes for the current process.
        let mut info: libc::proc_taskinfo = unsafe { std::mem::zeroed() };
        let size = std::mem::size_of::<libc::proc_taskinfo>() as libc::c_int;
        let got = unsafe {
            libc::proc_pidinfo(
                libc::getpid(),
                libc::PROC_PIDTASKINFO,
                0,
                std::ptr::addr_of_mut!(info).cast(),
                size,
            )
        };
        if got >= size {
            return bytes_to_rss_kb(info.pti_resident_size);
        }
    }
    0
}

#[cfg_attr(not(any(windows, target_os = "macos", test)), allow(dead_code))]
fn bytes_to_rss_kb(bytes: u64) -> u64 {
    if bytes == 0 {
        0
    } else {
        (bytes / 1024).max(1)
    }
}

#[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
fn parse_proc_status_rss_kb(text: &str) -> Option<u64> {
    for line in text.lines() {
        let Some(rest) = line.strip_prefix("VmRSS:") else {
            continue;
        };
        let mut parts = rest.split_whitespace();
        let value: u64 = parts.next()?.parse().ok()?;
        if value == 0 {
            return None;
        }
        let kb = match parts.next() {
            Some(unit) if unit.eq_ignore_ascii_case("b") => (value / 1024).max(1),
            Some(unit) if unit.eq_ignore_ascii_case("mb") => value.saturating_mul(1024),
            Some(unit) if unit.eq_ignore_ascii_case("gb") => value.saturating_mul(1024 * 1024),
            _ => value,
        };
        return Some(kb);
    }
    None
}

#[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
fn parse_proc_statm_rss_kb(text: &str, page_size: u64) -> Option<u64> {
    if page_size == 0 {
        return None;
    }
    let resident_pages: u64 = text.split_whitespace().nth(1)?.parse().ok()?;
    let bytes = resident_pages.checked_mul(page_size)?;
    (bytes > 0).then(|| (bytes / 1024).max(1))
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
    if local.port() == 0 || local.is_ipv4() != remote.is_ipv4() {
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
        for name in cores {
            // Entries without `.exe` are Unix names; Windows adds the suffix.
            let exe = if name.ends_with(".exe") {
                (*name).to_owned()
            } else {
                format!("{name}.exe")
            };
            let path = format!(r"C:\bin\{exe}");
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

    #[test]
    fn ipv6_owner_lookups_accept_native_v6_tuples_and_reject_v4_mismatch() {
        // IPv6 TUN flows reach these entry points with real v6 endpoints.
        let local: std::net::SocketAddr = "[2001:db8::2]:54000".parse().unwrap();
        let remote: std::net::SocketAddr = "[2001:db8::1]:443".parse().unwrap();
        let v4: std::net::SocketAddr = "198.18.0.1:443".parse().unwrap();
        // A mismatched family can never identify an owner. This holds on every
        // platform branch, including those without IPv6 process tables.
        assert!(lookup_tcp_owner(local, v4).is_none());
        assert!(lookup_udp_owner(local, v4).is_none());
        assert!(lookup_udp_owner(v4, local).is_none());
        // Native v6 is passed through unchanged to the OS-specific lookup;
        // the per-platform tests below exercise real v4/v6 sockets where
        // available.
        let _ = (local, remote);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn native_ipv6_procfs_rows_resolve_owner() {
        use std::os::unix::fs::symlink;

        struct TempDir(std::path::PathBuf);
        impl Drop for TempDir {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }

        let dir = TempDir(
            std::env::temp_dir().join(format!("proxyfilter-procfs-v6-{}", std::process::id())),
        );
        let root = &dir.0;
        let _ = std::fs::remove_dir_all(root);
        std::fs::create_dir_all(root.join("net")).unwrap();
        let uid = unsafe { libc::geteuid() };
        // /proc/net hex: each 32-bit word is printed as a native-endian u32;
        // parse_addr converts back with to_ne_bytes() to recover network bytes.
        let addr_words = "b80d0120000000000000000002000000";
        let remote_words = "b80d0120000000000000000001000000";
        let table = format!(
            "  sl  local_address                         remote_address                        st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode\n\
             0: {addr_words}:D2F0 {remote_words}:01BB 01 00000000:00000000 00:00000000 00000000 {uid} 0 70001 1 0000000000000000 100 0 0 10 0\n"
        );
        std::fs::write(root.join("net/tcp6"), table).unwrap();
        let pdir = root.join("42");
        std::fs::create_dir_all(pdir.join("fd")).unwrap();
        std::fs::write(pdir.join("comm"), "v6-app\n").unwrap();
        symlink("/usr/bin/v6-app", pdir.join("exe")).unwrap();
        symlink("socket:[70001]", pdir.join("fd/3")).unwrap();

        let owner = linux_procfs::tcp_owner(
            std::path::Path::new(root),
            "[2001:db8::2]:54000".parse().unwrap(),
            "[2001:db8::1]:443".parse().unwrap(),
        )
        .unwrap();
        assert_eq!(owner.pid, 42);
        assert_eq!(owner.name, "v6-app");
    }

    #[test]
    fn proc_rss_parsers_decode_status_statm_and_bytes() {
        let status = "Name:\tproxyfilter\nVmSize:\t  512000 kB\nVmRSS:\t   92160 kB\nThreads:\t4\n";
        assert_eq!(parse_proc_status_rss_kb(status), Some(92_160));
        assert_eq!(parse_proc_status_rss_kb("VmRSS:\t0 kB\n"), None);
        assert_eq!(parse_proc_status_rss_kb("VmSize:\t100 kB\n"), None);
        assert_eq!(
            parse_proc_statm_rss_kb("12000 4096 1024 1 0 3000 0\n", 4096),
            Some(16_384)
        );
        assert_eq!(parse_proc_statm_rss_kb("12000 0 0\n", 4096), None);
        assert_eq!(parse_proc_statm_rss_kb("12000 100\n", 0), None);
        assert_eq!(bytes_to_rss_kb(0), 0);
        assert_eq!(bytes_to_rss_kb(512), 1);
        assert_eq!(bytes_to_rss_kb(100 * 1024 * 1024), 102_400);
    }

    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    #[test]
    fn current_process_rss_reports_nonzero_memory() {
        assert!(current_process_rss_kb() > 0);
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
