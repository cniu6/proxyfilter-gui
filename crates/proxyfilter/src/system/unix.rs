//! Linux and macOS: XDG autostart / LaunchAgent, euid check and allocator
//! trim. Window helpers live in the per-OS submodules.
use std::io;
use std::path::{Component, Path, PathBuf};

use super::entries::LAUNCH_AGENT_LABEL;

#[cfg(all(feature = "desktop", target_os = "linux"))]
mod linux_window;
#[cfg(all(feature = "desktop", target_os = "linux"))]
pub(crate) use linux_window::*;
#[cfg(all(feature = "desktop", target_os = "macos"))]
mod macos_window;
#[cfg(all(feature = "desktop", target_os = "macos"))]
pub(crate) use macos_window::*;

#[derive(Debug, Clone, PartialEq, Eq)]
struct DesktopUser {
    home: PathBuf,
    /// `(uid, gid)` of the non-root desktop user when running elevated as root.
    owner: Option<(u32, u32)>,
}

fn clean_abs_path(raw: std::ffi::OsString) -> Option<PathBuf> {
    let path = PathBuf::from(raw);
    (path.is_absolute() && !path.components().any(|c| matches!(c, Component::ParentDir)))
        .then_some(path)
}

#[cfg(unix)]
fn passwd_entry_by_uid(uid: u32) -> Option<(PathBuf, u32, u32)> {
    use std::ffi::{CStr, OsStr};
    use std::os::unix::ffi::OsStrExt;

    let mut buf = vec![0u8; 4096];
    loop {
        let mut pwd = std::mem::MaybeUninit::<libc::passwd>::zeroed();
        let mut result: *mut libc::passwd = std::ptr::null_mut();
        // SAFETY: `pwd`, `buf`, and `result` are valid writable buffers of the stated lengths.
        let rc = unsafe {
            libc::getpwuid_r(
                uid,
                pwd.as_mut_ptr(),
                buf.as_mut_ptr().cast(),
                buf.len(),
                &mut result,
            )
        };
        if rc == libc::ERANGE && buf.len() < 65_536 {
            buf.resize(buf.len() * 2, 0);
            continue;
        }
        if rc != 0 || result.is_null() {
            return None;
        }
        // SAFETY: `result` is non-null, so `pwd` was initialized with strings stored in `buf`.
        let pwd = unsafe { pwd.assume_init() };
        if pwd.pw_dir.is_null() {
            return None;
        }
        let dir = unsafe { CStr::from_ptr(pwd.pw_dir) };
        let home = clean_abs_path(OsStr::from_bytes(dir.to_bytes()).to_os_string())?;
        return Some((home, pwd.pw_uid, pwd.pw_gid));
    }
}

#[cfg(unix)]
fn passwd_entry_by_name(name: &str) -> Option<(PathBuf, u32, u32)> {
    use std::ffi::{CStr, CString, OsStr};
    use std::os::unix::ffi::OsStrExt;

    if name.is_empty() || name.contains('\0') {
        return None;
    }
    let cname = CString::new(name).ok()?;
    let mut buf = vec![0u8; 4096];
    loop {
        let mut pwd = std::mem::MaybeUninit::<libc::passwd>::zeroed();
        let mut result: *mut libc::passwd = std::ptr::null_mut();
        // SAFETY: `cname` is NUL-terminated and output buffers are valid and writable.
        let rc = unsafe {
            libc::getpwnam_r(
                cname.as_ptr(),
                pwd.as_mut_ptr(),
                buf.as_mut_ptr().cast(),
                buf.len(),
                &mut result,
            )
        };
        if rc == libc::ERANGE && buf.len() < 65_536 {
            buf.resize(buf.len() * 2, 0);
            continue;
        }
        if rc != 0 || result.is_null() {
            return None;
        }
        // SAFETY: `result` is non-null, so `pwd` was initialized with strings stored in `buf`.
        let pwd = unsafe { pwd.assume_init() };
        if pwd.pw_dir.is_null() {
            return None;
        }
        let dir = unsafe { CStr::from_ptr(pwd.pw_dir) };
        let home = clean_abs_path(OsStr::from_bytes(dir.to_bytes()).to_os_string())?;
        return Some((home, pwd.pw_uid, pwd.pw_gid));
    }
}

#[cfg(unix)]
struct UserEnv<'a> {
    euid: u32,
    pkexec_uid: Option<&'a str>,
    sudo_user: Option<&'a str>,
    sudo_uid: Option<&'a str>,
    home: Option<std::ffi::OsString>,
}

#[cfg(unix)]
fn resolve_desktop_user_with(
    env: UserEnv<'_>,
    by_uid: impl Fn(u32) -> Option<(PathBuf, u32, u32)>,
    by_name: impl Fn(&str) -> Option<(PathBuf, u32, u32)>,
) -> Option<DesktopUser> {
    if env.euid == 0 {
        // When running as root via `pkexec` or `sudo`, resolve the real desktop
        // user's home from passwd instead of blindly trusting `HOME`.
        if let Some((home, uid, gid)) = env
            .pkexec_uid
            .and_then(|s| s.trim().parse::<u32>().ok())
            .filter(|&uid| uid != 0)
            .and_then(&by_uid)
        {
            return Some(DesktopUser {
                home,
                owner: Some((uid, gid)),
            });
        }
        if let Some((home, uid, gid)) = env
            .sudo_user
            .map(str::trim)
            .filter(|u| !u.is_empty() && *u != "root")
            .and_then(&by_name)
            .filter(|&(_, uid, _)| uid != 0)
        {
            return Some(DesktopUser {
                home,
                owner: Some((uid, gid)),
            });
        }
        if let Some((home, uid, gid)) = env
            .sudo_uid
            .and_then(|s| s.trim().parse::<u32>().ok())
            .filter(|&uid| uid != 0)
            .and_then(&by_uid)
        {
            return Some(DesktopUser {
                home,
                owner: Some((uid, gid)),
            });
        }
        if let Some((home, _, _)) = by_uid(0) {
            return Some(DesktopUser { home, owner: None });
        }
        return env
            .home
            .and_then(clean_abs_path)
            .map(|home| DesktopUser { home, owner: None });
    }
    if let Some(home) = env.home.and_then(clean_abs_path) {
        return Some(DesktopUser { home, owner: None });
    }
    by_uid(env.euid).map(|(home, _, _)| DesktopUser { home, owner: None })
}

#[cfg(unix)]
fn desktop_user() -> Option<DesktopUser> {
    // SAFETY: `geteuid` has no preconditions and never fails.
    let euid = unsafe { libc::geteuid() };
    let pkexec_uid = std::env::var("PKEXEC_UID").ok();
    let sudo_user = std::env::var("SUDO_USER").ok();
    let sudo_uid = std::env::var("SUDO_UID").ok();
    let home = std::env::var_os("HOME");
    resolve_desktop_user_with(
        UserEnv {
            euid,
            pkexec_uid: pkexec_uid.as_deref(),
            sudo_user: sudo_user.as_deref(),
            sudo_uid: sudo_uid.as_deref(),
            home,
        },
        passwd_entry_by_uid,
        passwd_entry_by_name,
    )
}

#[cfg(not(unix))]
fn desktop_user() -> Option<DesktopUser> {
    std::env::var_os("HOME")
        .and_then(clean_abs_path)
        .map(|home| DesktopUser { home, owner: None })
}

/// Per-user sign-in entry: an XDG autostart file on Linux, a LaunchAgent
/// on macOS. Nothing system-wide is touched.
fn autostart_target() -> Option<(PathBuf, PathBuf, Option<(u32, u32)>)> {
    let user = desktop_user()?;
    if cfg!(target_os = "macos") {
        let path = user
            .home
            .join("Library/LaunchAgents")
            .join(format!("{LAUNCH_AGENT_LABEL}.plist"));
        return Some((user.home, path, user.owner));
    }
    #[cfg(unix)]
    let running_as_root = unsafe { libc::geteuid() == 0 };
    #[cfg(not(unix))]
    let running_as_root = false;
    let config = std::env::var_os("XDG_CONFIG_HOME")
        .and_then(clean_abs_path)
        .filter(|p| !running_as_root || p.starts_with(&user.home))
        .unwrap_or_else(|| user.home.join(".config"));
    let path = config.join("autostart").join("proxyfilter-gui.desktop");
    Some((user.home, path, user.owner))
}

fn autostart_file() -> Option<PathBuf> {
    autostart_target().map(|(_, path, _)| path)
}

fn entry_enabled(path: Option<PathBuf>) -> bool {
    let Some(text) = path.and_then(|p| std::fs::read_to_string(p).ok()) else {
        return false;
    };
    !text.lines().any(|line| {
        let line = line.trim();
        line.eq_ignore_ascii_case("Hidden=true")
            || line.eq_ignore_ascii_case("X-GNOME-Autostart-enabled=false")
    })
}

pub(crate) fn autostart_enabled() -> bool {
    entry_enabled(autostart_file())
}

fn remove_entry(path: &Path) -> io::Result<()> {
    match std::fs::remove_file(path) {
        Err(err) if err.kind() != io::ErrorKind::NotFound => Err(err),
        _ => Ok(()),
    }
}

#[cfg(unix)]
fn restore_root_file_owner(file: &std::fs::File, folder: &Path, owner: Option<(u32, u32)>) {
    use std::os::unix::fs::{fchown, MetadataExt};
    // SAFETY: `geteuid` has no preconditions.
    if unsafe { libc::geteuid() != 0 } {
        return;
    }
    proxyfilter_core::config::give_to_folder_owner(file, folder);
    if let Some((uid, gid)) = owner {
        if uid != 0 && file.metadata().is_ok_and(|m| m.uid() == 0) {
            let _ = fchown(file, Some(uid), Some(gid));
        }
    }
}

#[cfg(unix)]
fn open_dir_nofollow(dir: &Path) -> io::Result<std::fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_DIRECTORY)
        .open(dir)?;
    if !file.metadata()?.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "autostart parent is not a directory",
        ));
    }
    Ok(file)
}

#[cfg(unix)]
fn ensure_dir_no_symlink(
    dir: &Path,
    base: Option<&Path>,
    owner: Option<(u32, u32)>,
) -> io::Result<()> {
    if let Some(base) = base {
        if let Ok(rel) = dir.strip_prefix(base) {
            let _ = open_dir_nofollow(base)?;
            let mut current = base.to_path_buf();
            for component in rel.components() {
                let Component::Normal(part) = component else {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "invalid autostart directory component",
                    ));
                };
                let parent = current.clone();
                current.push(part);
                match std::fs::symlink_metadata(&current) {
                    Ok(meta) => {
                        if meta.file_type().is_symlink() || !meta.is_dir() {
                            return Err(io::Error::new(
                                io::ErrorKind::InvalidInput,
                                "refusing to traverse symbolic link in autostart directory",
                            ));
                        }
                    }
                    Err(err) if err.kind() == io::ErrorKind::NotFound => {
                        std::fs::create_dir(&current)?;
                        let made = open_dir_nofollow(&current)?;
                        restore_root_file_owner(&made, &parent, owner);
                    }
                    Err(err) => return Err(err),
                }
            }
            let _ = open_dir_nofollow(dir)?;
            return Ok(());
        }
    }
    match std::fs::symlink_metadata(dir) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.is_dir() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "refusing to write autostart entry into a symbolic link",
                ));
            }
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            proxyfilter_core::config::create_folder(dir)?;
        }
        Err(err) => return Err(err),
    }
    let _ = open_dir_nofollow(dir)?;
    Ok(())
}

#[cfg(unix)]
fn write_autostart_atomic(
    path: &Path,
    base: Option<&Path>,
    text: &str,
    owner: Option<(u32, u32)>,
) -> io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    use std::sync::atomic::{AtomicU64, Ordering};

    static TMP_SEQ: AtomicU64 = AtomicU64::new(0);
    let dir = path.parent().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "autostart path has no parent directory",
        )
    })?;
    ensure_dir_no_symlink(dir, base, owner)?;

    // Reject an existing symlink or non-regular target file via both lstat and O_NOFOLLOW.
    match std::fs::symlink_metadata(path) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.is_file() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "refusing to overwrite symbolic link or non-regular autostart file",
                ));
            }
            let existing = std::fs::OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
                .open(path)?;
            if !existing.metadata()?.is_file() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "autostart target is not a regular file",
                ));
            }
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => {}
        Err(err) => return Err(err),
    }

    let stem = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("autostart");
    let (tmp, mut file) = (|| {
        for _ in 0..32 {
            let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
            let candidate = dir.join(format!(".{stem}.{}.{seq}.tmp", std::process::id()));
            let mut opts = std::fs::OpenOptions::new();
            opts.write(true)
                .create_new(true)
                .mode(0o600)
                .custom_flags(libc::O_NOFOLLOW);
            match opts.open(&candidate) {
                Ok(file) => return Ok((candidate, file)),
                Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(err) => return Err(err),
            }
        }
        Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "unable to allocate unique temporary autostart file",
        ))
    })()?;

    restore_root_file_owner(&file, dir, owner);

    let write_res = file
        .write_all(text.as_bytes())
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

pub(crate) fn set_autostart(enabled: bool, data_dir: &Path) -> io::Result<()> {
    if !cfg!(any(target_os = "linux", target_os = "macos")) {
        return Err(io::Error::from(io::ErrorKind::Unsupported));
    }
    let (base, path, owner) =
        autostart_target().ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))?;
    if !enabled {
        return remove_entry(&path);
    }
    let exe = std::env::current_exe()?;
    let target = if cfg!(target_os = "linux") {
        crate::core::update::install::appimage_file(
            &exe,
            std::env::var_os("APPIMAGE"),
            std::env::var_os("APPDIR"),
        )
        .unwrap_or(exe)
    } else {
        exe
    };
    let args = super::entries::autostart_args(&target, super::entries::custom_data_dir(data_dir));
    let text = if cfg!(target_os = "macos") {
        super::entries::launch_agent_plist(LAUNCH_AGENT_LABEL, &args)
    } else {
        super::entries::desktop_entry(&args)?
    };
    #[cfg(unix)]
    {
        write_autostart_atomic(&path, Some(&base), &text, owner)
    }
    #[cfg(not(unix))]
    {
        let _ = (base, owner, text);
        Err(io::Error::from(io::ErrorKind::Unsupported))
    }
}

pub(crate) fn is_elevated() -> bool {
    proxyfilter_engine::platform::is_process_elevated()
}

pub(crate) fn supports_memory_trim() -> bool {
    cfg!(any(
        all(target_os = "linux", target_env = "gnu"),
        target_os = "macos"
    ))
}

pub(crate) fn trim_working_set() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    {
        unsafe extern "C" {
            fn malloc_trim(pad: usize) -> core::ffi::c_int;
        }
        // SAFETY: `malloc_trim(0)` asks glibc to return free heap pages to the OS.
        unsafe {
            let _ = malloc_trim(0);
        }
    }
    #[cfg(target_os = "macos")]
    {
        unsafe extern "C" {
            fn malloc_zone_pressure_relief(zone: *mut core::ffi::c_void, goal: usize) -> usize;
        }
        // SAFETY: a NULL zone asks libmalloc to purge unused pages across all zones.
        unsafe {
            let _ = malloc_zone_pressure_relief(std::ptr::null_mut(), 0);
        }
    }
}

pub(crate) fn location_blocker() -> Option<super::LocationAccessOutcome> {
    None
}

pub(crate) fn request_location_access() -> super::LocationAccessOutcome {
    #[cfg(target_os = "macos")]
    {
        use proxyfilter_engine::wifi::LocationRequestOutcome;
        match proxyfilter_engine::wifi::request_location_authorization() {
            LocationRequestOutcome::Granted => super::LocationAccessOutcome::Granted,
            LocationRequestOutcome::Prompted => super::LocationAccessOutcome::Prompted,
            LocationRequestOutcome::DeniedOpenSettings => {
                let _ = super::open_location_privacy();
                super::LocationAccessOutcome::DeniedOpenSettings
            }
            LocationRequestOutcome::Unsupported => super::LocationAccessOutcome::Unsupported,
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        super::LocationAccessOutcome::Unsupported
    }
}

#[cfg(all(
    feature = "desktop",
    not(any(target_os = "macos", target_os = "linux"))
))]
pub(crate) fn hwnd_of(_: &gpui_kit::Window) -> Option<isize> {
    None
}

#[cfg(all(
    feature = "desktop",
    not(any(target_os = "macos", target_os = "linux"))
))]
pub(crate) fn hide_hwnd(_: isize) {}

#[cfg(all(
    feature = "desktop",
    not(any(target_os = "macos", target_os = "linux"))
))]
pub(crate) fn show_hwnd(_: isize) {}

#[cfg(all(
    feature = "desktop",
    not(any(target_os = "macos", target_os = "linux"))
))]
pub(crate) fn is_window_hidden_or_minimized(_: &gpui_kit::Window) -> bool {
    false
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::ffi::OsString;
    use std::os::unix::fs::symlink;

    #[test]
    fn atomic_autostart_write_replaces_content_and_rejects_symlinks() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        std::fs::create_dir_all(&home).unwrap();
        let target = home
            .join(".config")
            .join("autostart")
            .join("proxyfilter-gui.desktop");

        write_autostart_atomic(&target, Some(&home), "first", None).unwrap();
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "first");
        write_autostart_atomic(&target, Some(&home), "second", None).unwrap();
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "second");

        // No leftover temp files in autostart directory.
        let entries: Vec<_> = std::fs::read_dir(target.parent().unwrap())
            .unwrap()
            .flatten()
            .collect();
        assert_eq!(entries.len(), 1);

        // Symlink target file must be rejected.
        let decoy = dir.path().join("decoy.txt");
        std::fs::write(&decoy, "keep").unwrap();
        std::fs::remove_file(&target).unwrap();
        symlink(&decoy, &target).unwrap();
        assert!(write_autostart_atomic(&target, Some(&home), "overwrite", None).is_err());
        assert_eq!(std::fs::read_to_string(&decoy).unwrap(), "keep");

        // Symlink parent directory must be rejected.
        let link_home = dir.path().join("link-home");
        std::fs::create_dir_all(&link_home).unwrap();
        let real_cfg = dir.path().join("real-cfg");
        std::fs::create_dir_all(&real_cfg).unwrap();
        symlink(&real_cfg, link_home.join(".config")).unwrap();
        let linked_target = link_home
            .join(".config")
            .join("autostart")
            .join("proxyfilter-gui.desktop");
        assert!(write_autostart_atomic(&linked_target, Some(&link_home), "x", None).is_err());
    }

    #[test]
    fn root_desktop_user_prefers_pkexec_uid_and_sudo_user_over_home() {
        let lookup_uid = |uid: u32| match uid {
            1000 => Some((PathBuf::from("/home/alice"), 1000, 1000)),
            0 => Some((PathBuf::from("/root"), 0, 0)),
            _ => None,
        };
        let lookup_name = |name: &str| match name {
            "alice" => Some((PathBuf::from("/home/alice"), 1000, 1000)),
            _ => None,
        };

        let via_pkexec = resolve_desktop_user_with(
            UserEnv {
                euid: 0,
                pkexec_uid: Some("1000"),
                sudo_user: None,
                sudo_uid: None,
                home: Some(OsString::from("/tmp/poisoned")),
            },
            lookup_uid,
            lookup_name,
        )
        .unwrap();
        assert_eq!(via_pkexec.home, PathBuf::from("/home/alice"));
        assert_eq!(via_pkexec.owner, Some((1000, 1000)));

        let via_sudo = resolve_desktop_user_with(
            UserEnv {
                euid: 0,
                pkexec_uid: None,
                sudo_user: Some("alice"),
                sudo_uid: None,
                home: Some(OsString::from("/tmp/poisoned")),
            },
            lookup_uid,
            lookup_name,
        )
        .unwrap();
        assert_eq!(via_sudo.home, PathBuf::from("/home/alice"));
        assert_eq!(via_sudo.owner, Some((1000, 1000)));

        let root_only = resolve_desktop_user_with(
            UserEnv {
                euid: 0,
                pkexec_uid: None,
                sudo_user: None,
                sudo_uid: None,
                home: Some(OsString::from("/tmp/poisoned")),
            },
            lookup_uid,
            lookup_name,
        )
        .unwrap();
        assert_eq!(root_only.home, PathBuf::from("/root"));
        assert_eq!(root_only.owner, None);
    }
}
