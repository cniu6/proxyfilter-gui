//! Exported and temporary files that may hold passwords or private scripts.

use std::fs::File;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// Restrict an open regular file handle so only the current user (plus OS
/// administrators / SYSTEM on Windows) can read or modify it.
pub(crate) fn restrict_file_owner_only(file: &File) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.set_permissions(std::fs::Permissions::from_mode(0o600))
    }
    #[cfg(windows)]
    {
        let sid = current_user_sid_string()?;
        let sddl = if sid == "S-1-5-18" || sid == "S-1-5-32-544" {
            ADMIN_ONLY_SDDL.to_owned()
        } else {
            format!("{ADMIN_ONLY_SDDL}(A;;FA;;;{sid})")
        };
        restrict_windows_handle(file, &sddl)
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = file;
        Ok(())
    }
}

/// Like [`restrict_file_owner_only`], but for a file that a run with
/// administrator rights will execute: on Windows the signed-in user's ordinary
/// programs get no access either. On Unix the owner of such a file is root.
pub(crate) fn restrict_file_admin_only(file: &File) -> io::Result<()> {
    #[cfg(windows)]
    {
        restrict_windows_handle(file, ADMIN_ONLY_SDDL)
    }
    #[cfg(not(windows))]
    {
        restrict_file_owner_only(file)
    }
}

/// SYSTEM and Administrators only, without inherited entries.
#[cfg(windows)]
const ADMIN_ONLY_SDDL: &str = "D:P(A;;FA;;;SY)(A;;FA;;;BA)";

#[cfg(windows)]
fn current_user_sid_string() -> io::Result<String> {
    use std::ptr::null_mut;
    use windows_sys::Win32::Foundation::{CloseHandle, LocalFree, HANDLE};
    use windows_sys::Win32::Security::Authorization::ConvertSidToStringSidW;
    use windows_sys::Win32::Security::{GetTokenInformation, TokenUser, TOKEN_QUERY, TOKEN_USER};
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    unsafe {
        let mut token: HANDLE = null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return Err(io::Error::last_os_error());
        }
        struct TokenGuard(HANDLE);
        impl Drop for TokenGuard {
            fn drop(&mut self) {
                unsafe { CloseHandle(self.0) };
            }
        }
        let _token_guard = TokenGuard(token);

        let mut needed = 0u32;
        GetTokenInformation(token, TokenUser, null_mut(), 0, &mut needed);
        if needed == 0 {
            return Err(io::Error::last_os_error());
        }
        let mut buf = vec![0u64; (needed as usize).div_ceil(8)];
        if GetTokenInformation(
            token,
            TokenUser,
            buf.as_mut_ptr().cast(),
            needed,
            &mut needed,
        ) == 0
        {
            return Err(io::Error::last_os_error());
        }
        let user = &*(buf.as_ptr().cast::<TOKEN_USER>());
        let mut sid_str: *mut u16 = null_mut();
        if ConvertSidToStringSidW(user.User.Sid, &mut sid_str) == 0 || sid_str.is_null() {
            return Err(io::Error::last_os_error());
        }
        let mut len = 0usize;
        while *sid_str.add(len) != 0 {
            len += 1;
        }
        let out = String::from_utf16_lossy(std::slice::from_raw_parts(sid_str, len));
        LocalFree(sid_str.cast());
        Ok(out)
    }
}

#[cfg(windows)]
fn restrict_windows_handle(file: &File, sddl: &str) -> io::Result<()> {
    use std::os::windows::io::AsRawHandle;
    use std::ptr::null_mut;
    use windows_sys::Win32::Foundation::{LocalFree, HANDLE};
    use windows_sys::Win32::Security::Authorization::{
        ConvertStringSecurityDescriptorToSecurityDescriptorW, SetSecurityInfo, SDDL_REVISION_1,
        SE_FILE_OBJECT,
    };
    use windows_sys::Win32::Security::{
        GetSecurityDescriptorDacl, ACL, DACL_SECURITY_INFORMATION,
        PROTECTED_DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR,
    };

    let sddl_w: Vec<u16> = sddl.encode_utf16().chain(std::iter::once(0)).collect();

    unsafe {
        let mut sd: PSECURITY_DESCRIPTOR = null_mut();
        if ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl_w.as_ptr(),
            SDDL_REVISION_1,
            &mut sd,
            null_mut(),
        ) == 0
        {
            return Err(io::Error::last_os_error());
        }
        struct SdGuard(PSECURITY_DESCRIPTOR);
        impl Drop for SdGuard {
            fn drop(&mut self) {
                unsafe { LocalFree(self.0.cast()) };
            }
        }
        let _sd_guard = SdGuard(sd);

        let mut present = 0;
        let mut defaulted = 0;
        let mut dacl: *mut ACL = null_mut();
        if GetSecurityDescriptorDacl(sd, &mut present, &mut dacl, &mut defaulted) == 0 {
            return Err(io::Error::last_os_error());
        }
        let raw = file.as_raw_handle() as HANDLE;
        let status = SetSecurityInfo(
            raw,
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
            null_mut(),
            null_mut(),
            dacl,
            null_mut(),
        );
        if status != 0 {
            return Err(io::Error::from_raw_os_error(status as i32));
        }
    }
    Ok(())
}

/// Write an export that may hold passwords: only its owner can read it, also
/// when it replaces an older file. Refuses symlinks pointing to regular files.
pub(crate) fn write_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Ok(sym) = std::fs::symlink_metadata(path) {
        if sym.file_type().is_symlink() {
            // Allow `/dev/stdout` when attached to a pipe/terminal, but refuse
            // symlinks redirecting to regular files or dangling symlink targets.
            let non_regular_device = std::fs::metadata(path).is_ok_and(|m| !m.is_file());
            if !non_regular_device {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "refusing to write private export through a symbolic link",
                ));
            }
        }
    }
    let existing = match std::fs::metadata(path) {
        Ok(meta) => Some(meta),
        Err(err) if err.kind() == io::ErrorKind::NotFound => None,
        Err(err) => return Err(err),
    };
    // A terminal or pipe named as the target keeps its own mode.
    if existing.as_ref().is_some_and(|meta| !meta.is_file()) {
        let mut target = std::fs::OpenOptions::new().write(true).open(path)?;
        return target.write_all(bytes);
    }
    // An older export must be ours to change; lock it down before replacing it.
    if existing.is_some() {
        let old = private_options().open(path)?;
        reject_symlink_handle(&old)?;
        restrict_file_owner_only(&old)?;
    }
    let (staged, mut file) = create_beside(path)?;
    let written = reject_symlink_handle(&file)
        .and_then(|()| restrict_file_owner_only(&file))
        .and_then(|()| file.write_all(bytes))
        .and_then(|()| {
            keep_owner(&file, existing.as_ref());
            file.sync_all()
        });
    drop(file);
    let result = written.and_then(|()| std::fs::rename(&staged, path));
    if result.is_err() {
        let _ = std::fs::remove_file(&staged);
    }
    result
}

/// Options for a file whose access rights are about to be narrowed.
fn private_options() -> std::fs::OpenOptions {
    let mut options = std::fs::OpenOptions::new();
    options.write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600).custom_flags(libc::O_NOFOLLOW);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const GENERIC_WRITE_WITH_DAC: u32 = 0x4000_0000 | 0x0004_0000;
        const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        options
            .access_mode(GENERIC_WRITE_WITH_DAC)
            .share_mode(0)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    options
}

/// Reject an open handle if it refers to a symlink (Unix) or reparse point (Windows).
fn reject_symlink_handle(file: &File) -> io::Result<()> {
    #[cfg(unix)]
    {
        let meta = file.metadata()?;
        if meta.file_type().is_symlink() || !meta.is_file() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "refusing to write private export through a symbolic link",
            ));
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Foundation::HANDLE;
        use windows_sys::Win32::Storage::FileSystem::{
            GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_REPARSE_POINT,
        };
        let mut info = std::mem::MaybeUninit::<BY_HANDLE_FILE_INFORMATION>::zeroed();
        // SAFETY: `file` is a valid open handle and `info` is writable.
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
                "refusing to write private export through a reparse point",
            ));
        }
    }
    #[cfg(not(any(unix, windows)))]
    let _ = file;
    Ok(())
}

/// A new, empty file next to `path`, so that renaming it over `path` is atomic.
fn create_beside(path: &Path) -> io::Result<(PathBuf, File)> {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let name = path
        .file_name()
        .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?
        .to_string_lossy();
    for _ in 0..64 {
        let staged = path.with_file_name(format!(
            ".{name}.{}-{}.tmp",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        match private_options().create_new(true).open(&staged) {
            Ok(file) => return Ok((staged, file)),
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(err),
        }
    }
    Err(io::Error::from(io::ErrorKind::AlreadyExists))
}

/// A replaced export stays with whoever owned it, also when root writes it.
fn keep_owner(file: &File, previous: Option<&std::fs::Metadata>) {
    #[cfg(unix)]
    if let Some(previous) = previous {
        use std::os::unix::fs::{fchown, MetadataExt};
        let uid = previous.uid();
        let gid = previous.gid();
        if let Err(error) = fchown(file, Some(uid), Some(gid)) {
            tracing::warn!(
                %error,
                uid,
                gid,
                "could not preserve original owner on private file"
            );
        }
    }
    #[cfg(not(unix))]
    let _ = (file, previous);
}

#[cfg(all(test, unix))]
mod private_file_tests {
    use super::write_private;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn an_export_is_readable_by_its_owner_alone() {
        let path = std::env::temp_dir().join(format!("pf-export-{}.toml", std::process::id()));
        let _ = std::fs::remove_file(&path);
        for (start, text) in [(None, "new file"), (Some("a longer older export"), "short")] {
            if let Some(old) = start {
                std::fs::write(&path, old).unwrap();
                std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
            }
            write_private(&path, text.as_bytes()).unwrap();
            assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        let _ = std::fs::remove_file(path);
    }
}

#[cfg(all(test, windows))]
mod win_private_file_tests {
    use super::write_private;
    use std::os::windows::ffi::OsStrExt;
    use std::ptr::null_mut;
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Authorization::{
        ConvertSecurityDescriptorToStringSecurityDescriptorW,
        ConvertStringSecurityDescriptorToSecurityDescriptorW, GetNamedSecurityInfoW,
        SetNamedSecurityInfoW, SDDL_REVISION_1, SE_FILE_OBJECT,
    };
    use windows_sys::Win32::Security::{
        GetSecurityDescriptorDacl, ACL, DACL_SECURITY_INFORMATION,
        PROTECTED_DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR,
    };

    fn wide(s: &std::ffi::OsStr) -> Vec<u16> {
        s.encode_wide().chain(std::iter::once(0)).collect()
    }

    fn set_sddl(path: &std::path::Path, sddl: &str) {
        let sddl_w = wide(std::ffi::OsStr::new(sddl));
        let mut path_w = wide(path.as_os_str());
        let mut sd: PSECURITY_DESCRIPTOR = null_mut();
        unsafe {
            assert_ne!(
                ConvertStringSecurityDescriptorToSecurityDescriptorW(
                    sddl_w.as_ptr(),
                    SDDL_REVISION_1,
                    &mut sd,
                    null_mut(),
                ),
                0
            );
            let mut present = 0;
            let mut defaulted = 0;
            let mut dacl: *mut ACL = null_mut();
            assert_ne!(
                GetSecurityDescriptorDacl(sd, &mut present, &mut dacl, &mut defaulted),
                0
            );
            let status = SetNamedSecurityInfoW(
                path_w.as_mut_ptr(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
                null_mut(),
                null_mut(),
                dacl,
                null_mut(),
            );
            LocalFree(sd.cast());
            assert_eq!(status, 0);
        }
    }

    fn read_dacl_sddl(path: &std::path::Path) -> String {
        let path_w = wide(path.as_os_str());
        let mut sd: PSECURITY_DESCRIPTOR = null_mut();
        unsafe {
            let status = GetNamedSecurityInfoW(
                path_w.as_ptr(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION,
                null_mut(),
                null_mut(),
                null_mut(),
                null_mut(),
                &mut sd,
            );
            assert_eq!(status, 0);
            let mut str_ptr: *mut u16 = null_mut();
            let mut str_len = 0u32;
            let ok = ConvertSecurityDescriptorToStringSecurityDescriptorW(
                sd,
                SDDL_REVISION_1,
                DACL_SECURITY_INFORMATION,
                &mut str_ptr,
                &mut str_len,
            );
            LocalFree(sd.cast());
            assert_ne!(ok, 0);
            let mut n = 0usize;
            while *str_ptr.add(n) != 0 {
                n += 1;
            }
            let out = String::from_utf16_lossy(std::slice::from_raw_parts(str_ptr, n));
            LocalFree(str_ptr.cast());
            out
        }
    }

    #[test]
    fn a_file_for_an_elevated_run_grants_nothing_to_the_signed_in_user() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("run.ps1");
        let file = super::private_options()
            .create_new(true)
            .open(&path)
            .unwrap();
        super::restrict_file_admin_only(&file).unwrap();
        drop(file);
        let sddl = read_dacl_sddl(&path);
        assert!(sddl.starts_with("D:P"), "got {sddl}");
        assert_eq!(sddl.matches('(').count(), 2, "got {sddl}");
        assert!(sddl.contains(";SY)") && sddl.contains(";BA)"), "got {sddl}");
    }

    #[test]
    fn an_export_on_windows_strips_world_read_and_grants_owner_only() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("exported.toml");

        // Case 1: brand-new export file must have a protected DACL without Everyone/Users/Authenticated Users.
        write_private(&path, b"new secret export").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "new secret export");
        let sddl_new = read_dacl_sddl(&path);
        assert!(
            sddl_new.starts_with("D:P"),
            "expected protected DACL, got {sddl_new}"
        );
        for forbidden in [";WD)", ";BU)", ";AU)"] {
            assert!(
                !sddl_new.contains(forbidden),
                "export DACL exposed {forbidden}: {sddl_new}"
            );
        }

        // Case 2: overwriting an existing world-readable file must replace its DACL before writing.
        set_sddl(&path, "D:P(A;;FA;;;WD)");
        assert!(read_dacl_sddl(&path).contains(";WD)"));
        write_private(&path, b"short").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "short");
        let sddl_replaced = read_dacl_sddl(&path);
        assert!(
            sddl_replaced.starts_with("D:P") && !sddl_replaced.contains(";WD)"),
            "expected WD stripped, got {sddl_replaced}"
        );
    }
}
