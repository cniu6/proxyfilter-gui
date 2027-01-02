//! Undo what a run left in the kernel or the OS when it was killed, logged
//! out or powered off before it could stop. Everything here only removes
//! state that carries our own marker and that no running instance uses, so
//! calling it while another instance runs changes nothing of that instance.
//!
//! What needs no sweep because the kernel drops it with our handles: eBPF
//! links, the Linux TUN device and its route table, Windows WFP dynamic
//! sessions, WinDivert filters, our WFP redirect callout and Wintun adapters
//! (with every route that points at them).

use ipnet::IpNet;
use serde::{Deserialize, Serialize};
use std::io;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::RwLock;

/// Upper bound on a persisted leftover route list (256 KiB).
const MAX_ROUTE_FILE_BYTES: usize = 256 * 1024;

/// Where route lists are kept between runs. Unset (tests, tools) means no
/// files are written and only marker-based cleanup runs.
static DIR: RwLock<Option<PathBuf>> = RwLock::new(None);

/// Keep the lists of temporary routes under `data_dir`.
pub fn init(data_dir: &Path) {
    if let Ok(mut dir) = DIR.write() {
        *dir = Some(data_dir.join("leftovers"));
    }
}

fn file(name: &str) -> Option<PathBuf> {
    let dir = DIR.read().ok()?.clone()?;
    Some(dir.join(format!("{name}.json")))
}

/// One route we added, enough to delete exactly that route again.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct RouteEntry {
    pub prefix: IpNet,
    /// Interface name on Unix, the interface LUID in decimal on Windows.
    pub nic: String,
    /// Gateway IP string, optionally carrying an IPv6 scope ID (e.g. `fe80::1%en0`).
    pub gateway: Option<String>,
}

/// Lists of routes, one file per owner.
pub(crate) mod routes {
    use super::*;

    /// Overwrite the list `name`; an empty list removes the file.
    pub(crate) fn record(name: &str, entries: &[RouteEntry]) {
        let Some(path) = file(name) else { return };
        let result = if entries.is_empty() {
            match std::fs::remove_file(&path) {
                Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
                other => other,
            }
        } else {
            serde_json::to_vec(entries)
                .map_err(io::Error::other)
                .and_then(|bytes| write_atomic(&path, &bytes))
        };
        if let Err(err) = result {
            tracing::warn!(%err, name, "route list could not be saved");
        }
    }

    /// The list a previous run left, if any. Opens without following symlinks
    /// or reparse points, verifies it is a regular file, and caps reads at 256 KiB.
    pub(crate) fn load(name: &str) -> Vec<RouteEntry> {
        let Some(path) = file(name) else {
            return Vec::new();
        };
        let bytes = match read_regular_file(&path, MAX_ROUTE_FILE_BYTES) {
            Ok(Some(bytes)) => bytes,
            Ok(None) => return Vec::new(),
            Err(err) => {
                tracing::warn!(%err, name, "unsafe or unreadable route list was rejected");
                return Vec::new();
            }
        };
        serde_json::from_slice(&bytes).unwrap_or_else(|_| {
            tracing::warn!(name, "unreadable route list was discarded");
            Vec::new()
        })
    }
}

/// A kind of leftover that a sweep removed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Leftover {
    /// Linux nftables redirect table and its policy rule.
    NftRedirect,
    /// Linux TUN policy rules.
    TunPolicy,
    /// Routes a killed run of the retired NIC-pinning mode left behind.
    NicRoutes,
    /// Windows routes that kept proxy servers off the TUN adapter.
    TunBypassRoutes,
    /// macOS pf redirect anchor.
    PfRedirect,
    /// macOS Network Extension proxy still switched on.
    NetworkExtension,
}

/// Remove every leftover this platform can have. Never fails: a step that
/// cannot run is logged and skipped.
pub fn sweep() -> Vec<Leftover> {
    let mut found = Vec::new();
    #[cfg(target_os = "linux")]
    linux(&mut found);
    #[cfg(target_os = "macos")]
    macos(&mut found);
    #[cfg(windows)]
    windows(&mut found);
    for item in &found {
        tracing::warn!(
            ?item,
            "removed what a run that did not stop cleanly left behind"
        );
    }
    found
}

#[cfg(target_os = "linux")]
fn linux(found: &mut Vec<Leftover>) {
    use crate::redirect::nft::stale;
    for entries in [
        &crate::redirect::nft::ruleset::ENTRIES,
        &crate::redirect::gateway::rules::ENTRIES,
    ] {
        match stale::reclaim(entries, crate::redirect::cmd::run, stale::listening) {
            Ok(true) => found.push(Leftover::NftRedirect),
            Ok(false) => {}
            Err(err) => tracing::debug!(%err, "nftables leftover check skipped"),
        }
    }
    let mut tun = false;
    for family in ["-4", "-6"] {
        match crate::tun::unix_tun::linux_policy::reclaim(family) {
            Ok(removed) => tun |= removed,
            Err(err) => tracing::debug!(%err, family, "TUN leftover check skipped"),
        }
    }
    if tun {
        found.push(Leftover::TunPolicy);
    }
    let marked = crate::kernel_routes::unix::flush_marked();
    if crate::kernel_routes::unix::undo_saved() || marked {
        found.push(Leftover::NicRoutes);
    }
}

#[cfg(target_os = "macos")]
fn macos(found: &mut Vec<Leftover>) {
    match crate::redirect::pf::rules::reclaim(port_in_use) {
        Ok(true) => found.push(Leftover::PfRedirect),
        Ok(false) => {}
        Err(err) => tracing::debug!(%err, "pf leftover check skipped"),
    }
    if crate::redirect::ne::stop_leftover() {
        found.push(Leftover::NetworkExtension);
    }
    if crate::kernel_routes::unix::undo_saved() {
        found.push(Leftover::NicRoutes);
    }
}

#[cfg(windows)]
fn windows(found: &mut Vec<Leftover>) {
    if crate::kernel_routes::windows::undo_saved() {
        found.push(Leftover::NicRoutes);
    }
    if crate::tun::undo_saved_bypass_routes() {
        found.push(Leftover::TunBypassRoutes);
    }
}

/// Whether something listens on loopback `port`. A free port binds; a port
/// that only has closed connections in TIME_WAIT still binds because std
/// sets `SO_REUSEADDR` on Unix.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) fn port_in_use(port: u16, v6: bool) -> bool {
    let addr: std::net::SocketAddr = if v6 {
        (std::net::Ipv6Addr::LOCALHOST, port).into()
    } else {
        (std::net::Ipv4Addr::LOCALHOST, port).into()
    };
    match std::net::TcpListener::bind(addr) {
        Ok(_) => false,
        Err(err) => err.kind() == io::ErrorKind::AddrInUse,
    }
}

fn is_symlink_or_reparse(meta: &std::fs::Metadata) -> bool {
    if meta.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
        if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return true;
        }
    }
    false
}

/// On macOS, `/var`, `/tmp`, and `/etc` are SIP-protected OS symlinks into `/private`.
fn is_macos_system_root_symlink(path: &Path) -> bool {
    #[cfg(target_os = "macos")]
    {
        matches!(path.to_str(), Some("/var" | "/tmp" | "/etc"))
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = path;
        false
    }
}

/// Reject symbolic links or NTFS reparse points along every existing directory
/// component of `dir`.
fn check_ancestors_no_link(dir: &Path) -> io::Result<()> {
    let mut current = PathBuf::new();
    for component in dir.components() {
        match component {
            Component::Prefix(_) | Component::RootDir => {
                current.push(component.as_os_str());
            }
            Component::CurDir => {}
            Component::ParentDir => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "parent directory traversal is not allowed",
                ));
            }
            Component::Normal(part) => {
                current.push(part);
                if is_macos_system_root_symlink(&current) {
                    continue;
                }
                match std::fs::symlink_metadata(&current) {
                    Ok(meta) => {
                        if is_symlink_or_reparse(&meta) {
                            return Err(io::Error::new(
                                io::ErrorKind::InvalidInput,
                                "a directory component is a symbolic link or reparse point",
                            ));
                        }
                        if !meta.is_dir() {
                            return Err(io::Error::new(
                                io::ErrorKind::InvalidInput,
                                "a directory component is not a directory",
                            ));
                        }
                    }
                    Err(err) if err.kind() == io::ErrorKind::NotFound => break,
                    Err(err) => return Err(err),
                }
            }
        }
    }
    Ok(())
}

/// Open `path` without following symlinks/reparse points or blocking on FIFOs,
/// check `metadata().is_file()`, and cap the read at `max_bytes`.
fn read_regular_file(path: &Path, max_bytes: usize) -> io::Result<Option<Vec<u8>>> {
    use std::io::Read;

    if let Some(parent) = path.parent() {
        check_ancestors_no_link(parent)?;
    }
    let mut opts = std::fs::OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT;
        opts.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let file = match opts.open(path) {
        Ok(file) => file,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(err),
    };
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Foundation::HANDLE;
        use windows_sys::Win32::Storage::FileSystem::{
            GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_REPARSE_POINT,
        };
        let mut info = std::mem::MaybeUninit::<BY_HANDLE_FILE_INFORMATION>::zeroed();
        // SAFETY: `file` is an open handle owned by this function and `info` is writable.
        if unsafe { GetFileInformationByHandle(file.as_raw_handle() as HANDLE, info.as_mut_ptr()) }
            == 0
        {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: initialized by `GetFileInformationByHandle` on success.
        let info = unsafe { info.assume_init() };
        if info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "refusing to read reparse point file",
            ));
        }
    }
    if !file.metadata()?.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "leftover file is not a regular file",
        ));
    }
    let mut bytes = Vec::new();
    file.take(max_bytes as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > max_bytes {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "leftover file exceeds size limit",
        ));
    }
    Ok(Some(bytes))
}

/// Replace `path` with `bytes` so a reader never sees half a file.
pub(crate) fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    use std::io::Write;
    static TMP_SEQ: AtomicU64 = AtomicU64::new(0);
    let dir = path
        .parent()
        .ok_or_else(|| io::Error::other("no parent directory"))?;
    check_ancestors_no_link(dir)?;
    proxyfilter_core::config::create_folder(dir)?;
    check_ancestors_no_link(dir)?;
    match std::fs::symlink_metadata(path) {
        Ok(meta) if is_symlink_or_reparse(&meta) || !meta.is_file() => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "target path is a symbolic link, reparse point, or non-regular file",
            ));
        }
        Ok(_) => {}
        Err(err) if err.kind() == io::ErrorKind::NotFound => {}
        Err(err) => return Err(err),
    }
    let stem = path.file_name().and_then(|n| n.to_str()).unwrap_or("state");
    let (tmp, mut file) = (|| {
        for _ in 0..16 {
            let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
            let candidate = dir.join(format!(".{stem}.{}.{seq}.tmp", std::process::id()));
            let mut options = std::fs::OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600).custom_flags(libc::O_NOFOLLOW);
            }
            #[cfg(windows)]
            {
                use std::os::windows::fs::OpenOptionsExt;
                use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT;
                options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
            }
            match options.open(&candidate) {
                Ok(file) => return Ok((candidate, file)),
                Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(err) => return Err(err),
            }
        }
        Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "unable to allocate unique temporary file",
        ))
    })()?;
    proxyfilter_core::config::give_to_folder_owner(&file, dir);
    let write_res = file
        .write_all(bytes)
        .and_then(|()| file.sync_all())
        .and_then(|()| {
            drop(file);
            std::fs::rename(&tmp, path)
        });
    if write_res.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    write_res
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_listening_port_is_seen_and_a_free_one_is_not() {
        // Tests running beside this one can hold a just-closed port a moment
        // longer (a child between fork and exec) or be given it at once, so
        // one busy answer after the drop says nothing: try a few fresh ports.
        let freed = (0..20).any(|_| {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let port = listener.local_addr().unwrap().port();
            assert!(port_in_use(port, false));
            drop(listener);
            !port_in_use(port, false)
        });
        assert!(freed);
    }

    #[test]
    fn route_lists_round_trip_only_after_init() {
        assert!(routes::load("unit-test-routes").is_empty());
        let dir = tempfile::tempdir().unwrap();
        init(dir.path());
        let entry = RouteEntry {
            prefix: "10.20.0.0/16".parse().unwrap(),
            nic: "wlan1".into(),
            gateway: Some("192.168.42.1".into()),
        };
        routes::record("unit-test-routes", std::slice::from_ref(&entry));
        assert_eq!(routes::load("unit-test-routes"), vec![entry]);
        routes::record("unit-test-routes", &[]);
        assert!(routes::load("unit-test-routes").is_empty());
        assert!(!dir.path().join("leftovers/unit-test-routes.json").exists());
        if let Ok(mut d) = DIR.write() {
            *d = None;
        }
    }

    #[test]
    fn atomic_writes_replace_the_whole_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sub").join("state.json");
        write_atomic(&path, b"first, longer").unwrap();
        write_atomic(&path, b"second").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"second");
        assert!(!path.with_extension("tmp").exists());
    }

    #[test]
    fn read_regular_file_enforces_256k_limit_and_rejects_directories() {
        let dir = tempfile::tempdir().unwrap();
        let big = dir.path().join("oversized.json");
        std::fs::write(&big, vec![b' '; MAX_ROUTE_FILE_BYTES + 1]).unwrap();
        assert_eq!(
            read_regular_file(&big, MAX_ROUTE_FILE_BYTES)
                .unwrap_err()
                .kind(),
            io::ErrorKind::InvalidData
        );

        let exact = dir.path().join("exact.json");
        std::fs::write(&exact, vec![b'a'; MAX_ROUTE_FILE_BYTES]).unwrap();
        assert_eq!(
            read_regular_file(&exact, MAX_ROUTE_FILE_BYTES)
                .unwrap()
                .unwrap()
                .len(),
            MAX_ROUTE_FILE_BYTES
        );

        let sub = dir.path().join("a-dir");
        std::fs::create_dir(&sub).unwrap();
        assert!(read_regular_file(&sub, MAX_ROUTE_FILE_BYTES).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn unix_symlinks_are_rejected_for_load_and_atomic_write_ancestors() {
        use std::os::unix::fs::symlink;

        let dir = tempfile::tempdir().unwrap();
        let real = dir.path().join("real.json");
        std::fs::write(&real, b"[]").unwrap();
        let link = dir.path().join("link.json");
        symlink(&real, &link).unwrap();
        assert!(read_regular_file(&link, MAX_ROUTE_FILE_BYTES).is_err());
        assert!(write_atomic(&link, b"[]").is_err());

        let target_dir = dir.path().join("real-dir");
        std::fs::create_dir(&target_dir).unwrap();
        let link_dir = dir.path().join("link-dir");
        symlink(&target_dir, &link_dir).unwrap();
        assert!(write_atomic(&link_dir.join("sub").join("state.json"), b"[]").is_err());
    }
}
