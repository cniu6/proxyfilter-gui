//! The folder that only an administrator can change. It holds what the boot
//! service is allowed to run: its copy of the program, when the original sits
//! somewhere a normal user can replace, and its copy of the startup scripts.

use super::ServiceError;
use crate::core::startup_scripts::{self, CONFIG_FILE};
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// What the last install copied, so a later edit or update shows as pending.
const STAMP_FILE: &str = "applied.txt";
static REPLACE_SEQ: AtomicU64 = AtomicU64::new(0);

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

#[cfg(windows)]
fn strip_extended_prefix(path: PathBuf) -> PathBuf {
    let raw = path.to_string_lossy();
    if let Some(rest) = raw.strip_prefix(r"\\?\") {
        // Keep UNC extended paths intact; normalize standard local drive paths for SCM.
        if !rest.starts_with(r"UNC\") {
            return PathBuf::from(rest);
        }
    }
    path
}

#[cfg(windows)]
fn has_reparse_ancestor(path: &Path) -> bool {
    use std::os::windows::fs::MetadataExt;
    use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
    path.ancestors().any(|part| {
        if part.as_os_str().is_empty() {
            return false;
        }
        match fs::symlink_metadata(part) {
            Ok(meta) => {
                meta.file_type().is_symlink()
                    || (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0)
            }
            Err(_) => true,
        }
    })
}

/// Checks whether a Windows SID belongs to LocalSystem, Builtin Administrators,
/// or NT SERVICE\TrustedInstaller.
#[cfg(windows)]
unsafe fn is_windows_admin_sid(sid: *mut core::ffi::c_void) -> bool {
    use windows_sys::Win32::Security::{
        GetSidIdentifierAuthority, GetSidSubAuthority, GetSidSubAuthorityCount, IsWellKnownSid,
        WinBuiltinAdministratorsSid, WinLocalSystemSid,
    };
    if sid.is_null() {
        return false;
    }
    if IsWellKnownSid(sid, WinLocalSystemSid) != 0
        || IsWellKnownSid(sid, WinBuiltinAdministratorsSid) != 0
    {
        return true;
    }
    // NT SERVICE\TrustedInstaller = S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464
    const TI_SUBS: [u32; 6] = [
        80,
        956_008_885,
        3_418_522_649,
        1_831_038_044,
        1_853_292_631,
        2_271_478_464,
    ];
    let auth = GetSidIdentifierAuthority(sid);
    let count_ptr = GetSidSubAuthorityCount(sid);
    if auth.is_null() || count_ptr.is_null() {
        return false;
    }
    if (*auth).Value != [0, 0, 0, 0, 0, 5] || *count_ptr != TI_SUBS.len() as u8 {
        return false;
    }
    for (idx, expected) in TI_SUBS.iter().enumerate() {
        let sub = GetSidSubAuthority(sid, idx as u32);
        if sub.is_null() || *sub != *expected {
            return false;
        }
    }
    true
}

/// Verifies on Windows that `path`'s owner is an administrator/system SID and
/// no non-admin active ACCESS_ALLOWED ACE grants write/delete/ACL-modify rights.
#[cfg(windows)]
fn windows_acl_admin_only(path: &Path) -> bool {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Security::{
        AclSizeInformation, GetAce, GetAclInformation, GetFileSecurityW, GetSecurityDescriptorDacl,
        GetSecurityDescriptorOwner, ACCESS_ALLOWED_ACE, ACL, ACL_SIZE_INFORMATION,
        DACL_SECURITY_INFORMATION, OWNER_SECURITY_INFORMATION,
    };
    const ACCESS_ALLOWED_ACE_TYPE: u8 = 0;
    const ACCESS_ALLOWED_OBJECT_ACE_TYPE: u8 = 5;
    const INHERIT_ONLY_ACE: u8 = 0x08;
    // Any file/dir write, append, delete, child-delete, or ACL/owner modification bit.
    const WRITE_BITS: u32 = 0x0002 // FILE_WRITE_DATA / FILE_ADD_FILE
        | 0x0004 // FILE_APPEND_DATA / FILE_ADD_SUBDIRECTORY
        | 0x0010 // FILE_WRITE_EA
        | 0x0040 // FILE_DELETE_CHILD
        | 0x0100 // FILE_WRITE_ATTRIBUTES
        | 0x0001_0000 // DELETE
        | 0x0004_0000 // WRITE_DAC
        | 0x0008_0000 // WRITE_OWNER
        | 0x4000_0000 // GENERIC_WRITE
        | 0x1000_0000; // GENERIC_ALL

    let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let info_flags = OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION;
    let mut needed = 0u32;
    // SAFETY: probing required descriptor byte size.
    unsafe {
        GetFileSecurityW(
            wide.as_ptr(),
            info_flags,
            std::ptr::null_mut(),
            0,
            &mut needed,
        );
    }
    if needed == 0 {
        return false;
    }
    let mut buf = vec![0u64; (needed as usize).div_ceil(std::mem::size_of::<u64>())];
    // SAFETY: `buf` is 8-byte aligned and at least `needed` bytes long.
    if unsafe {
        GetFileSecurityW(
            wide.as_ptr(),
            info_flags,
            buf.as_mut_ptr().cast(),
            needed,
            &mut needed,
        )
    } == 0
    {
        return false;
    }
    let sd = buf.as_ptr().cast::<core::ffi::c_void>().cast_mut();

    let mut owner: *mut core::ffi::c_void = std::ptr::null_mut();
    let mut owner_defaulted = 0;
    // SAFETY: `sd` is a valid security descriptor returned by `GetFileSecurityW`.
    if unsafe { GetSecurityDescriptorOwner(sd, &mut owner, &mut owner_defaulted) } == 0
        || !unsafe { is_windows_admin_sid(owner) }
    {
        return false;
    }

    let mut dacl_present = 0;
    let mut dacl: *mut ACL = std::ptr::null_mut();
    let mut dacl_defaulted = 0;
    // SAFETY: `sd` is valid; NULL DACL means unrestricted Everyone access and is rejected.
    if unsafe { GetSecurityDescriptorDacl(sd, &mut dacl_present, &mut dacl, &mut dacl_defaulted) }
        == 0
        || dacl_present == 0
        || dacl.is_null()
    {
        return false;
    }

    let mut size_info = ACL_SIZE_INFORMATION::default();
    // SAFETY: `dacl` points inside `buf`.
    if unsafe {
        GetAclInformation(
            dacl,
            (&mut size_info as *mut ACL_SIZE_INFORMATION).cast(),
            std::mem::size_of::<ACL_SIZE_INFORMATION>() as u32,
            AclSizeInformation,
        )
    } == 0
    {
        return false;
    }

    for idx in 0..size_info.AceCount {
        let mut ace_ptr: *mut core::ffi::c_void = std::ptr::null_mut();
        // SAFETY: `idx < AceCount`.
        if unsafe { GetAce(dacl, idx, &mut ace_ptr) } == 0 || ace_ptr.is_null() {
            return false;
        }
        // SAFETY: every ACE begins with an `ACCESS_ALLOWED_ACE`-compatible `Header`.
        let ace = unsafe { &*ace_ptr.cast::<ACCESS_ALLOWED_ACE>() };
        if (ace.Header.AceFlags & INHERIT_ONLY_ACE) != 0 {
            continue;
        }
        if ace.Header.AceType == ACCESS_ALLOWED_ACE_TYPE {
            if (ace.Mask & WRITE_BITS) != 0 {
                let sid = (&ace.SidStart as *const u32)
                    .cast::<core::ffi::c_void>()
                    .cast_mut();
                if !unsafe { is_windows_admin_sid(sid) } {
                    return false;
                }
            }
        } else if ace.Header.AceType == ACCESS_ALLOWED_OBJECT_ACE_TYPE {
            // Fail closed on unexpected object-allow ACEs carrying write bits.
            if (ace.Mask & WRITE_BITS) != 0 {
                return false;
            }
        }
    }
    true
}

/// Resolves `path` to a canonical path only if changing `path` or ANY of its
/// pre- or post-canonicalization ancestors requires administrator/root rights.
#[cfg(unix)]
fn canonical_admin_only(path: &Path) -> Option<PathBuf> {
    use std::os::unix::fs::MetadataExt;
    // Check pre-canonicalization ancestors so a user-writable ancestor symlink
    // pointing into `/usr/bin` can never pass.
    let pre_ok = path.ancestors().all(|part| {
        if part.as_os_str().is_empty() {
            return true;
        }
        fs::symlink_metadata(part)
            .is_ok_and(|m| m.uid() == 0 && (m.file_type().is_symlink() || (m.mode() & 0o022 == 0)))
    });
    if !pre_ok {
        return None;
    }
    let real = fs::canonicalize(path).ok()?;
    let real_ok = real.ancestors().all(|part| {
        fs::symlink_metadata(part)
            .is_ok_and(|m| !m.file_type().is_symlink() && m.uid() == 0 && (m.mode() & 0o022 == 0))
    });
    real_ok.then_some(real)
}

/// Resolves `path` to a canonical path only if neither `path` nor any ancestor
/// is a reparse point/junction, it lives under Program Files, and its NTFS owner
/// and DACL restrict write access to administrators/SYSTEM/TrustedInstaller.
#[cfg(windows)]
fn canonical_admin_only(path: &Path) -> Option<PathBuf> {
    if has_reparse_ancestor(path) {
        return None;
    }
    let root = program_files().and_then(|root| fs::canonicalize(root).ok())?;
    let real = fs::canonicalize(path).ok()?;
    if !real.starts_with(&root) || has_reparse_ancestor(&real) {
        return None;
    }
    for ancestor in real.ancestors() {
        if !ancestor.starts_with(&root) {
            break;
        }
        if !windows_acl_admin_only(ancestor) {
            return None;
        }
        if ancestor == root {
            break;
        }
    }
    Some(strip_extended_prefix(real))
}

#[cfg(not(any(unix, windows)))]
fn canonical_admin_only(_: &Path) -> Option<PathBuf> {
    None
}

/// Whether changing `path` takes administrator or root rights.
pub(crate) fn admin_only(path: &Path) -> bool {
    canonical_admin_only(path).is_some()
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
    canonical_admin_only(&dir).ok_or(ServiceError::UnsafePath)
}

/// The program the service should run. One that only administrators can change
/// is used at its canonical path, so package updates reach the service; any
/// other is copied into the protected folder.
pub(super) fn program(source: &Path) -> Result<PathBuf, ServiceError> {
    if let Some(real) = canonical_admin_only(source) {
        if !in_app_image(source) && !in_app_image(&real) {
            return Ok(real);
        }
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

struct TempCleanup(Option<PathBuf>);

impl Drop for TempCleanup {
    fn drop(&mut self) {
        if let Some(path) = self.0.take() {
            let _ = fs::remove_file(path);
        }
    }
}

/// Copy `source` over `target` through a new sibling file, so a running copy
/// is never written into and failures roll back without deleting `target`.
fn replace(source: &Path, target: &Path) -> io::Result<()> {
    let parent = target
        .parent()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "target has no parent"))?;
    let pid = std::process::id();
    let seq = REPLACE_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let new = parent.join(format!(".{PROGRAM}.{pid}.{seq}.{nanos}.new"));

    let mut dst_opts = fs::OpenOptions::new();
    dst_opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        dst_opts.mode(0o755).custom_flags(libc::O_NOFOLLOW);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT;
        dst_opts.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }

    let mut dst = dst_opts.open(&new)?;
    let mut cleanup = TempCleanup(Some(new.clone()));

    let mut src_opts = fs::OpenOptions::new();
    src_opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        src_opts.custom_flags(libc::O_NOFOLLOW);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT;
        src_opts.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let mut src = src_opts.open(source)?;
    if !src.metadata()?.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "service source must be a regular file",
        ));
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        dst.set_permissions(fs::Permissions::from_mode(0o755))?;
    }
    io::copy(&mut src, &mut dst)?;
    dst.sync_all()?;
    drop(dst);
    drop(src);

    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_SHARING_VIOLATION};
        use windows_sys::Win32::Storage::FileSystem::{
            MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
        };
        let src_w: Vec<u16> = new.as_os_str().encode_wide().chain([0]).collect();
        let dst_w: Vec<u16> = target.as_os_str().encode_wide().chain([0]).collect();
        // SAFETY: both strings are NUL-terminated UTF-16 paths.
        let moved = unsafe {
            MoveFileExW(
                src_w.as_ptr(),
                dst_w.as_ptr(),
                MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
            )
        };
        if moved == 0 {
            let err = io::Error::last_os_error();
            let raw = err.raw_os_error().map(|c| c as u32);
            if matches!(raw, Some(ERROR_ACCESS_DENIED | ERROR_SHARING_VIOLATION)) && target.exists()
            {
                // Running service binary cannot be overwritten directly, but can be renamed aside.
                let old = target.with_extension(format!("old-{nanos}-{seq}"));
                fs::rename(target, &old)?;
                if let Err(rename_err) = fs::rename(&new, target) {
                    // Roll back the original binary so the service is never left missing its executable.
                    let _ = fs::rename(&old, target);
                    return Err(rename_err);
                }
            } else {
                return Err(err);
            }
        }
        cleanup.0 = None;
        // Earlier copies that were still running can be removed by now.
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

    #[cfg(not(windows))]
    {
        fs::rename(&new, target)?;
        cleanup.0 = None;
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

fn write_stamp_atomic(dir: &Path, content: &str) -> io::Result<()> {
    let target = dir.join(STAMP_FILE);
    let pid = std::process::id();
    let seq = REPLACE_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = dir.join(format!(".{STAMP_FILE}.{pid}.{seq}.tmp"));
    let mut opts = fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o644).custom_flags(libc::O_NOFOLLOW);
    }
    let mut file = opts.open(&tmp)?;
    let mut cleanup = TempCleanup(Some(tmp.clone()));
    file.write_all(content.as_bytes())?;
    file.sync_all()?;
    drop(file);
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Storage::FileSystem::{
            MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
        };
        let src_w: Vec<u16> = tmp.as_os_str().encode_wide().chain([0]).collect();
        let dst_w: Vec<u16> = target.as_os_str().encode_wide().chain([0]).collect();
        if unsafe {
            MoveFileExW(
                src_w.as_ptr(),
                dst_w.as_ptr(),
                MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
    }
    #[cfg(not(windows))]
    {
        fs::rename(&tmp, &target)?;
    }
    cleanup.0 = None;
    Ok(())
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
    #[cfg(windows)]
    if has_reparse_ancestor(data_dir) {
        return Err(ServiceError::UnsafePath);
    }
    let invalid = |error: anyhow::Error| {
        ServiceError::Io(io::Error::new(
            io::ErrorKind::InvalidData,
            error.to_string(),
        ))
    };
    let scripts = startup_scripts::load_config(data_dir).map_err(invalid)?;
    startup_scripts::save_config_admin_only(&dir, &scripts).map_err(invalid)?;
    write_stamp_atomic(&dir, &stamp).map_err(ServiceError::Io)
}

fn file_stamp(path: &Path) -> String {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_file() => {
            let modified = meta
                .modified()
                .ok()
                .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
                .map_or(0, |age| age.as_nanos());
            format!("{} {modified}", meta.len())
        }
        _ => "-".to_owned(),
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
        let leftovers = fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().ends_with(".new"))
            .count();
        assert_eq!(leftovers, 0);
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

    #[cfg(unix)]
    #[test]
    fn user_writable_ancestor_symlink_into_root_dir_is_not_admin_only() {
        use std::os::unix::fs::symlink;
        let dir = tempfile_dir("ancestor-link");
        let link = dir.join("bin-link");
        if symlink("/usr/bin", &link).is_ok() {
            assert!(!admin_only(&link));
            if Path::new("/usr/bin/env").exists() {
                assert!(!admin_only(&link.join("env")));
            }
        }
        let _ = fs::remove_dir_all(dir);
    }

    #[cfg(windows)]
    #[test]
    fn user_temp_folder_is_not_admin_only() {
        let dir = tempfile_dir("non-admin");
        assert!(!admin_only(&dir));
        assert!(!windows_acl_admin_only(&dir));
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
