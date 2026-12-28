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
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::RwLock;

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

    /// The list a previous run left, if any.
    pub(crate) fn load(name: &str) -> Vec<RouteEntry> {
        let Some(path) = file(name) else {
            return Vec::new();
        };
        let Ok(bytes) = std::fs::read(&path) else {
            return Vec::new();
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
    /// Routes of the DirectNIC engine.
    DirectNicRoutes,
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
    let marked = crate::direct_nic::unix_routes::flush_marked();
    if crate::direct_nic::unix_routes::undo_saved() || marked {
        found.push(Leftover::DirectNicRoutes);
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
    if crate::direct_nic::unix_routes::undo_saved() {
        found.push(Leftover::DirectNicRoutes);
    }
}

#[cfg(windows)]
fn windows(found: &mut Vec<Leftover>) {
    if crate::direct_nic::undo_saved_windows_routes() {
        found.push(Leftover::DirectNicRoutes);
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

/// Replace `path` with `bytes` so a reader never sees half a file.
pub(crate) fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    use std::io::Write;
    static TMP_SEQ: AtomicU64 = AtomicU64::new(0);
    let dir = path
        .parent()
        .ok_or_else(|| io::Error::other("no parent directory"))?;
    proxyfilter_core::config::create_folder(dir)?;
    if dir.is_symlink() {
        return Err(io::Error::other("the folder is a symbolic link"));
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
}
