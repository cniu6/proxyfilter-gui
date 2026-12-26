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

/// Whether changing `path` takes administrator or root rights: on Unix, it and
/// every folder above it belong to root and nobody else may write them.
#[cfg(unix)]
pub(crate) fn admin_only(path: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    let Ok(real) = fs::canonicalize(path) else {
        return false;
    };
    real.ancestors()
        .all(|part| fs::symlink_metadata(part).is_ok_and(|m| m.uid() == 0 && m.mode() & 0o022 == 0))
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

/// An AppImage is mounted only while it runs, so nothing inside it can be
/// named by a service.
fn in_app_image(path: &Path) -> bool {
    cfg!(target_os = "linux")
        && std::env::var_os("APPDIR").is_some_and(|mount| {
            let mount = Path::new(&mount);
            mount.parent().is_some() && path.starts_with(mount)
        })
}

fn prepare_dir() -> Result<PathBuf, ServiceError> {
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
    if admin_only(source) && !in_app_image(source) {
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

/// Copy `source` over `target` through a new file, so a running copy is never
/// written into.
fn replace(source: &Path, target: &Path) -> io::Result<()> {
    let new = target.with_extension("new");
    let _ = fs::remove_file(&new);
    fs::copy(source, &new)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&new, fs::Permissions::from_mode(0o755))?;
    }
    // Windows refuses to replace a running program but lets it be renamed.
    #[cfg(windows)]
    if target.exists() {
        let nanos = std::time::SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let old = target.with_extension(format!("old-{nanos}"));
        fs::rename(target, &old)?;
    }
    fs::rename(&new, target)?;
    // Earlier copies that were still running can be removed by now.
    #[cfg(windows)]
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
    restrict(&dir.join(CONFIG_FILE)).map_err(ServiceError::Io)?;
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

/// Drop the copies with the service. A Windows service that is still stopping
/// keeps its program; the scripts are removed first.
pub(super) fn remove() {
    let Some(dir) = dir() else { return };
    let _ = fs::remove_file(dir.join(CONFIG_FILE));
    let _ = fs::remove_file(dir.join(STAMP_FILE));
    let _ = fs::remove_dir_all(dir);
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
