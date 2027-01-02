//! The folder that only an administrator can change. It holds what the boot
//! service is allowed to run: its copy of the program, when the original sits
//! somewhere a normal user can replace, and its copy of the startup scripts.

use super::ServiceError;
use crate::core::startup_scripts::{self, CONFIG_FILE};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

/// What the last install copied, so a later edit or update shows as pending.
const STAMP_FILE: &str = "applied.txt";

const PROGRAM: &str = if cfg!(windows) {
    "proxyfilter.exe"
} else {
    "proxyfilter"
};

pub(crate) fn dir() -> Option<PathBuf> {
    #[cfg(target_os = "linux")]
    {
        Some(PathBuf::from("/opt/proxyfiltergui-service"))
    }
    #[cfg(target_os = "macos")]
    {
        Some(PathBuf::from(
            "/Library/Application Support/ProxyFilterGUI Service",
        ))
    }
    #[cfg(windows)]
    {
        program_files().map(|root| root.join("ProxyFilterGUI Service"))
    }
    #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
    {
        None
    }
}

/// The real Program Files folder, asked from the system: the environment
/// variable of the same name can be set by the user.
#[cfg(windows)]
fn program_files() -> Option<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::System::Com::CoTaskMemFree;
    use windows_sys::Win32::UI::Shell::{FOLDERID_ProgramFiles, SHGetKnownFolderPath};
    let mut raw: windows_sys::core::PWSTR = std::ptr::null_mut();
    // SAFETY: `raw` receives a NUL-terminated string that is freed below.
    let status =
        unsafe { SHGetKnownFolderPath(&FOLDERID_ProgramFiles, 0, std::ptr::null_mut(), &mut raw) };
    let path = (status >= 0 && !raw.is_null()).then(|| {
        let mut len = 0;
        // SAFETY: the string is NUL-terminated, so every read is inside it.
        while unsafe { *raw.add(len) } != 0 {
            len += 1;
        }
        // SAFETY: `len` code units were just read from `raw`.
        let units = unsafe { std::slice::from_raw_parts(raw, len) };
        PathBuf::from(std::ffi::OsString::from_wide(units))
    });
    // SAFETY: freeing null is allowed.
    unsafe { CoTaskMemFree(raw.cast()) };
    path
}

/// `admin_group` accepts folders the macOS `admin` group may write.
#[cfg_attr(not(any(unix, test)), allow(dead_code))]
fn unix_entry_is_admin_only(uid: u32, gid: u32, mode: u32, admin_group: bool) -> bool {
    uid == 0 && (mode & 0o002 == 0) && (mode & 0o020 == 0 || gid == 0 || (admin_group && gid == 80))
}

/// Whether changing `path` takes administrator or root rights: on Unix, it and
/// every folder above it (both before and after resolving symlinks) belong to
/// root and nobody without root/admin rights may write them.
#[cfg(unix)]
pub(crate) fn admin_only(path: &Path) -> bool {
    closed_to_users(path, cfg!(target_os = "macos"))
}

#[cfg(unix)]
fn closed_to_users(path: &Path, admin_group: bool) -> bool {
    use std::os::unix::fs::MetadataExt;
    let Ok(abs) = std::path::absolute(path) else {
        return false;
    };
    let check_part = |part: &Path| -> bool {
        fs::symlink_metadata(part).is_ok_and(|m| {
            if m.file_type().is_symlink() {
                m.uid() == 0
            } else {
                unix_entry_is_admin_only(m.uid(), m.gid(), m.mode(), admin_group)
            }
        })
    };
    if !abs.ancestors().all(check_part) {
        return false;
    }
    let Ok(real) = fs::canonicalize(path) else {
        return false;
    };
    real.ancestors().all(|part| {
        fs::symlink_metadata(part)
            .is_ok_and(|m| unix_entry_is_admin_only(m.uid(), m.gid(), m.mode(), admin_group))
    })
}

/// Whether changing `path` takes administrator rights: it is under Program Files.
#[cfg(windows)]
pub(crate) fn admin_only(path: &Path) -> bool {
    let Some(root) = program_files().and_then(|root| fs::canonicalize(root).ok()) else {
        return false;
    };
    fs::canonicalize(path).is_ok_and(|real| real.starts_with(root))
}

#[cfg(not(any(unix, windows)))]
pub(crate) fn admin_only(_: &Path) -> bool {
    false
}

/// Whether the service may run `source` where it is. On macOS any program of an
/// administrator account can replace what is in `/Applications` without asking
/// for a password, so that folder is not good enough for a root service.
#[cfg(unix)]
fn may_run_in_place(source: &Path) -> bool {
    closed_to_users(source, false)
}

#[cfg(not(unix))]
fn may_run_in_place(source: &Path) -> bool {
    admin_only(source)
}

/// An AppImage is mounted only while it runs, so nothing inside it can be
/// named by a service.
fn in_app_image(path: &Path) -> bool {
    cfg!(target_os = "linux")
        && std::env::var_os("APPDIR").is_some_and(|mount| {
            let mount = Path::new(&mount);
            mount.parent().is_some() && path.starts_with(mount)
        })
}

pub(crate) fn prepare_dir() -> Result<PathBuf, ServiceError> {
    let dir = dir().ok_or(ServiceError::Unsupported)?;
    fs::create_dir_all(&dir).map_err(ServiceError::Io)?;
    let meta = fs::symlink_metadata(&dir).map_err(ServiceError::Io)?;
    if !meta.is_dir() {
        return Err(ServiceError::UnsafePath);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).map_err(ServiceError::Io)?;
    }
    if !admin_only(&dir) {
        return Err(ServiceError::UnsafePath);
    }
    Ok(dir)
}

/// The program the service should run. One that only administrators can change
/// is used where it is, so package updates reach the service; any other is
/// copied into the protected folder.
pub(super) fn program(source: &Path) -> Result<PathBuf, ServiceError> {
    if may_run_in_place(source) && !in_app_image(source) {
        return Ok(source.to_path_buf());
    }
    let dir = prepare_dir()?;
    let target = dir.join(PROGRAM);
    replace(source, &target).map_err(ServiceError::Io)?;
    #[cfg(windows)]
    if let Some(parent) = source.parent() {
        copy_drivers(&parent.join("drivers"), &dir.join("drivers")).map_err(ServiceError::Io)?;
    }
    Ok(target)
}

/// Where the service's copy of the program lives, when it runs a copy.
#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
pub(super) fn program_copy() -> Option<PathBuf> {
    dir().map(|dir| dir.join(PROGRAM))
}

/// Replace the service's copy with `source` after an upgrade. The startup
/// scripts, and what was recorded about them, are left as they are: taking
/// newly edited ones needs the user to apply them.
#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
pub(super) fn update_program(source: &Path) -> Result<(), ServiceError> {
    let dir = prepare_dir()?;
    replace(source, &dir.join(PROGRAM)).map_err(ServiceError::Io)?;
    #[cfg(windows)]
    if let Some(parent) = source.parent() {
        // Drivers of an older version go; one still loaded cannot, and is
        // then compared and overwritten by the copy below.
        let _ = fs::remove_dir_all(dir.join("drivers"));
        copy_drivers(&parent.join("drivers"), &dir.join("drivers")).map_err(ServiceError::Io)?;
    }
    let stamp = dir.join(STAMP_FILE);
    if let Ok(applied) = fs::read_to_string(&stamp) {
        fs::write(&stamp, with_program(&applied, &file_stamp(source))).map_err(ServiceError::Io)?;
    }
    Ok(())
}

/// `applied` with its program line naming the program of `stamp`.
#[cfg_attr(
    not(any(windows, target_os = "linux", target_os = "macos")),
    allow(dead_code)
)]
fn with_program(applied: &str, stamp: &str) -> String {
    applied
        .lines()
        .map(|line| {
            if line.starts_with("program ") {
                format!("program {stamp}\n")
            } else {
                format!("{line}\n")
            }
        })
        .collect()
}

/// Copy `source` over `target` through a new file, so a running copy is never
/// written into. Rolls back the moved-aside previous binary if the final
/// rename fails.
fn replace(source: &Path, target: &Path) -> io::Result<()> {
    replace_with_rename(source, target, cfg!(windows), |from, to| {
        fs::rename(from, to)
    })
}

fn replace_with_rename(
    source: &Path,
    target: &Path,
    move_aside_existing: bool,
    mut rename_fn: impl FnMut(&Path, &Path) -> io::Result<()>,
) -> io::Result<()> {
    let nanos = std::time::SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let new = target.with_extension(format!("new-{}-{nanos}", std::process::id()));
    let _ = fs::remove_file(&new);
    fs::copy(source, &new)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Err(err) = fs::set_permissions(&new, fs::Permissions::from_mode(0o755)) {
            let _ = fs::remove_file(&new);
            return Err(err);
        }
    }
    // Windows refuses to replace a running program but lets it be renamed.
    let moved_old = if move_aside_existing && target.exists() {
        let old = target.with_extension(format!("old-{nanos}"));
        if let Err(err) = rename_fn(target, &old) {
            let _ = fs::remove_file(&new);
            return Err(err);
        }
        Some(old)
    } else {
        None
    };
    if let Err(err) = rename_fn(&new, target) {
        if let Some(old) = &moved_old {
            let _ = rename_fn(old, target);
        }
        let _ = fs::remove_file(&new);
        return Err(err);
    }
    // Earlier copies that were still running can be removed by now.
    if move_aside_existing {
        if let Some(entries) = target.parent().and_then(|dir| fs::read_dir(dir).ok()) {
            for entry in entries.flatten() {
                let old = entry
                    .path()
                    .extension()
                    .is_some_and(|ext| ext.to_string_lossy().starts_with("old-"));
                if old {
                    let _ = fs::remove_file(entry.path());
                }
            }
        }
    }
    Ok(())
}

/// The driver files some packages ship beside the program. Each is checked
/// against its pinned digest when the engine loads it.
#[cfg(windows)]
fn copy_drivers(source: &Path, target: &Path) -> io::Result<()> {
    let entries = match fs::read_dir(source) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    fs::create_dir_all(target)?;
    for entry in entries {
        let entry = entry?;
        let kind = entry.file_type()?;
        let to = target.join(entry.file_name());
        if kind.is_dir() {
            copy_drivers(&entry.path(), &to)?;
        } else if kind.is_file() {
            replace_file(&entry.path(), &to)?;
        }
    }
    Ok(())
}

/// A driver the running service has loaded cannot be overwritten; leave one
/// that is already the same.
#[cfg(windows)]
fn replace_file(source: &Path, target: &Path) -> io::Result<()> {
    if fs::read(target).is_ok_and(|old| fs::read(source).is_ok_and(|new| new == old)) {
        return Ok(());
    }
    fs::copy(source, target).map(|_| ())
}

/// Copy the startup scripts where the service reads them. They are parsed and
/// written out again, so nothing but a valid script list is ever copied.
pub(super) fn apply(data_dir: &Path, source: &Path, program: &Path) -> Result<(), ServiceError> {
    let dir = prepare_dir()?;
    // Taken before reading, so an edit made meanwhile still shows as pending.
    let stamp = stamp(data_dir, (program != source).then_some(source));
    let config = startup_scripts::config_path(data_dir);
    if fs::symlink_metadata(&config).is_ok_and(|m| m.file_type().is_symlink()) {
        return Err(ServiceError::UnsafePath);
    }
    let invalid = |error: anyhow::Error| {
        ServiceError::Io(io::Error::new(
            io::ErrorKind::InvalidData,
            error.to_string(),
        ))
    };
    let scripts = startup_scripts::load_config(data_dir).map_err(invalid)?;
    startup_scripts::save_config(&dir, &scripts).map_err(invalid)?;
    #[cfg(windows)]
    if let Err(err) = restrict(&dir.join(CONFIG_FILE)) {
        let _ = fs::remove_file(dir.join(CONFIG_FILE));
        return Err(ServiceError::Io(err));
    }
    fs::write(dir.join(STAMP_FILE), stamp).map_err(ServiceError::Io)
}

/// Scripts may hold secrets and came from a private folder: keep other local
/// users out, which a file under Program Files would otherwise let in.
#[cfg(windows)]
fn restrict(path: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStringExt;
    use std::os::windows::process::CommandExt;
    use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let mut buf = [0u16; 260];
    // SAFETY: the length passed matches the buffer.
    let len = unsafe { GetSystemDirectoryW(buf.as_mut_ptr(), buf.len() as u32) } as usize;
    if len == 0 || len >= buf.len() {
        return Err(io::Error::last_os_error());
    }
    let system = PathBuf::from(std::ffi::OsString::from_wide(&buf[..len]));
    let status = std::process::Command::new(system.join("icacls.exe"))
        .arg(path)
        .args([
            "/inheritance:r",
            "/grant:r",
            "*S-1-5-18:F",
            "*S-1-5-32-544:F",
        ])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .status()?;
    if status.success() {
        Ok(())
    } else {
        Err(io::Error::other("icacls failed"))
    }
}

fn file_stamp(path: &Path) -> String {
    match fs::metadata(path) {
        Ok(meta) => {
            let modified = meta
                .modified()
                .ok()
                .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
                .map_or(0, |age| age.as_nanos());
            format!("{} {modified}", meta.len())
        }
        Err(_) => "-".to_owned(),
    }
}

/// `copied` names the program only when the service runs a copy of it.
fn stamp(data_dir: &Path, copied: Option<&Path>) -> String {
    format!(
        "scripts {}\nprogram {}\n",
        file_stamp(&startup_scripts::config_path(data_dir)),
        copied.map_or_else(|| "-".to_owned(), file_stamp),
    )
}

fn is_behind(applied: &str, data_dir: &Path, exe: &Path) -> bool {
    let copied = !applied.lines().any(|line| line == "program -");
    applied != stamp(data_dir, copied.then_some(exe))
}

/// Whether the service still runs older scripts or an older program than this
/// one, or was installed before it kept copies at all.
pub(crate) fn pending(data_dir: &Path) -> bool {
    let Some(dir) = dir() else { return false };
    let Ok(applied) = fs::read_to_string(dir.join(STAMP_FILE)) else {
        return true;
    };
    std::env::current_exe().is_ok_and(|exe| is_behind(&applied, data_dir, &exe))
}

/// Drop the copies with the service, the scripts first.
pub(super) fn remove() {
    let Some(dir) = dir() else { return };
    let _ = fs::remove_file(dir.join(CONFIG_FILE));
    let _ = fs::remove_file(dir.join(STAMP_FILE));
    // A Windows service reports that it stopped a moment before its process
    // lets go of the program.
    for _ in 0..15 {
        match fs::remove_dir_all(&dir) {
            Err(error) if cfg!(windows) && error.kind() != io::ErrorKind::NotFound => {
                std::thread::sleep(std::time::Duration::from_millis(200));
            }
            _ => break,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replacing_the_copy_leaves_the_new_bytes_and_no_leftover() {
        let dir = tempfile_dir("replace");
        let source = dir.join("source");
        let target = dir.join(PROGRAM);
        fs::write(&source, "new").unwrap();
        fs::write(&target, "old").unwrap();
        replace(&source, &target).unwrap();
        assert_eq!(fs::read_to_string(&target).unwrap(), "new");
        assert!(!target.with_extension("new").exists());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_refreshed_program_keeps_what_was_applied_of_the_scripts() {
        assert_eq!(
            with_program("scripts 10 1\nprogram 20 2\n", "30 3"),
            "scripts 10 1\nprogram 30 3\n"
        );
    }

    #[test]
    fn edited_scripts_and_an_updated_program_show_as_pending() {
        let dir = tempfile_dir("stamp");
        let exe = dir.join("program");
        fs::write(&exe, "one").unwrap();
        let copied = stamp(&dir, Some(&exe));
        let in_place = stamp(&dir, None);
        assert!(!is_behind(&copied, &dir, &exe));
        assert!(!is_behind(&in_place, &dir, &exe));

        fs::write(&exe, "a longer program").unwrap();
        assert!(is_behind(&copied, &dir, &exe));
        assert!(!is_behind(&in_place, &dir, &exe));

        fs::write(startup_scripts::config_path(&dir), "enabled = true\n").unwrap();
        assert!(is_behind(&in_place, &dir, &exe));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn failed_second_rename_restores_previous_program_copy_and_cleans_staging() {
        let dir = tempfile_dir("rollback-replace");
        let source = dir.join("source");
        let target = dir.join(PROGRAM);
        fs::write(&source, "candidate").unwrap();
        fs::write(&target, "original").unwrap();

        let mut calls = 0usize;
        let err = replace_with_rename(&source, &target, true, |from, to| {
            calls += 1;
            if calls == 2 {
                return Err(io::Error::new(io::ErrorKind::PermissionDenied, "locked"));
            }
            fs::rename(from, to)
        })
        .unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
        assert_eq!(fs::read_to_string(&target).unwrap(), "original");
        let leftovers: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().contains(".new-"))
            .collect();
        assert!(
            leftovers.is_empty(),
            "leftover staging files: {leftovers:?}"
        );
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn unix_admin_only_accepts_macos_admin_group_and_rejects_world_or_staff_write() {
        assert!(unix_entry_is_admin_only(0, 0, 0o755, false));
        assert!(unix_entry_is_admin_only(0, 0, 0o775, false));
        // macOS `/Applications` is `root:admin` (gid 80) 0775.
        assert!(unix_entry_is_admin_only(0, 80, 0o775, true));
        assert!(!unix_entry_is_admin_only(0, 80, 0o775, false));
        // `staff` (gid 20) group-write or world-write or non-root owner is never admin-only.
        assert!(!unix_entry_is_admin_only(0, 20, 0o775, true));
        assert!(!unix_entry_is_admin_only(0, 0, 0o777, true));
        assert!(!unix_entry_is_admin_only(1000, 0, 0o755, false));
    }

    /// Every program of an administrator can write there without a password.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_program_in_the_applications_folder_is_copied() {
        assert!(!may_run_in_place(Path::new("/Applications")));
        assert!(may_run_in_place(Path::new("/usr/bin/true")));
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_others_can_write_is_not_admin_only() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile_dir("writable");
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o777)).unwrap();
        assert!(!admin_only(&dir));
        assert!(!admin_only(&dir.join("missing")));
        let _ = fs::remove_dir_all(dir);
    }

    /// The `tempfile` crate is absent from headless builds.
    fn tempfile_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("pf-protected-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }
}
