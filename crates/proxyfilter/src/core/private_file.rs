//! Exported files that may hold passwords.

use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

struct TempGuard(Option<PathBuf>);

impl Drop for TempGuard {
    fn drop(&mut self) {
        if let Some(path) = self.0.take() {
            let _ = std::fs::remove_file(path);
        }
    }
}

fn temp_name(path: &Path, attempt: u32) -> PathBuf {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let stem = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("export");
    let pid = std::process::id();
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    parent.join(format!(".{stem}.{pid}.{seq}.{nanos}.{attempt}.tmp"))
}

/// Write an export that may hold passwords: atomically replaces regular files
/// without following symlinks or exposing plaintext under permissive permissions.
pub(crate) fn write_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) => {
            if is_link_or_reparse(&meta) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "refusing to write secrets through a symbolic link or reparse point",
                ));
            }
            if !meta.is_file() {
                // Explicit device or pipe target keeps its own mode without renaming.
                return write_special_target(path, bytes);
            }
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => {}
        Err(err) => return Err(err),
    }

    let (tmp_path, mut file) = create_private_temp(path)?;
    let mut guard = TempGuard(Some(tmp_path.clone()));
    file.write_all(bytes)?;
    file.sync_all()?;
    drop(file);
    replace_file(&tmp_path, path)?;
    guard.0 = None;
    Ok(())
}

fn is_link_or_reparse(meta: &std::fs::Metadata) -> bool {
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

fn write_special_target(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT;
        options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let mut file = options.open(path)?;
    let meta = file.metadata()?;
    if is_link_or_reparse(&meta) || meta.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "target file type changed during private write",
        ));
    }
    file.write_all(bytes)
}

#[cfg(unix)]
fn create_private_temp(target: &Path) -> io::Result<(PathBuf, std::fs::File)> {
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    for attempt in 0..32u32 {
        let tmp = temp_name(target, attempt);
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW)
            .open(&tmp)
        {
            Ok(file) => {
                // Enforce 0o600 explicitly even if the process umask is unexpected.
                if let Err(err) = file.set_permissions(std::fs::Permissions::from_mode(0o600)) {
                    drop(file);
                    let _ = std::fs::remove_file(&tmp);
                    return Err(err);
                }
                return Ok((tmp, file));
            }
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(err),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "failed to allocate private temp file",
    ))
}

#[cfg(unix)]
fn replace_file(tmp: &Path, target: &Path) -> io::Result<()> {
    // Re-check right before rename so a symlink swapped in meanwhile is rejected.
    if let Ok(meta) = std::fs::symlink_metadata(target) {
        if meta.file_type().is_symlink() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "refusing to replace a symbolic link",
            ));
        }
    }
    std::fs::rename(tmp, target)
}

#[cfg(windows)]
fn create_private_temp(target: &Path) -> io::Result<(PathBuf, std::fs::File)> {
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::io::FromRawHandle;
    use windows_sys::Win32::Foundation::{
        CloseHandle, GetLastError, ERROR_FILE_EXISTS, HANDLE, INVALID_HANDLE_VALUE,
    };
    use windows_sys::Win32::Security::{
        AddAccessAllowedAce, GetLengthSid, GetTokenInformation, InitializeAcl,
        InitializeSecurityDescriptor, SetSecurityDescriptorControl, SetSecurityDescriptorDacl,
        TokenUser, ACCESS_ALLOWED_ACE, ACL, SECURITY_ATTRIBUTES, SECURITY_DESCRIPTOR,
        SE_DACL_PROTECTED, TOKEN_QUERY, TOKEN_USER,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, CREATE_NEW, FILE_ALL_ACCESS, FILE_ATTRIBUTE_NORMAL,
        FILE_FLAG_OPEN_REPARSE_POINT, FILE_GENERIC_WRITE,
    };
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    const ACL_REVISION: u32 = 2;
    const SECURITY_DESCRIPTOR_REVISION: u32 = 1;

    struct HandleGuard(HANDLE);
    impl Drop for HandleGuard {
        fn drop(&mut self) {
            if !self.0.is_null() && self.0 != INVALID_HANDLE_VALUE {
                // SAFETY: handle opened by `OpenProcessToken`.
                unsafe { CloseHandle(self.0) };
            }
        }
    }

    let mut token: HANDLE = std::ptr::null_mut();
    // SAFETY: queries the current process token for read-only user SID lookup.
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let _token_guard = HandleGuard(token);

    let mut needed = 0u32;
    // SAFETY: probing required byte length for `TokenUser`.
    unsafe { GetTokenInformation(token, TokenUser, std::ptr::null_mut(), 0, &mut needed) };
    if needed == 0 {
        return Err(io::Error::last_os_error());
    }
    let mut token_buf = vec![0u64; (needed as usize).div_ceil(std::mem::size_of::<u64>())];
    // SAFETY: `token_buf` is 8-byte aligned and at least `needed` bytes long.
    if unsafe {
        GetTokenInformation(
            token,
            TokenUser,
            token_buf.as_mut_ptr().cast(),
            needed,
            &mut needed,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `GetTokenInformation(TokenUser)` initialized a `TOKEN_USER` prefix in `token_buf`.
    let user_sid = unsafe { (*token_buf.as_ptr().cast::<TOKEN_USER>()).User.Sid };
    if user_sid.is_null() {
        return Err(io::Error::other("current process user SID is null"));
    }

    // SAFETY: `user_sid` is a valid SID returned inside `token_buf`.
    let sid_len = unsafe { GetLengthSid(user_sid) } as usize;
    let acl_bytes =
        (std::mem::size_of::<ACL>() + std::mem::size_of::<ACCESS_ALLOWED_ACE>() + sid_len + 3) & !3;
    let mut acl_buf = vec![0u64; acl_bytes.div_ceil(std::mem::size_of::<u64>())];
    let acl_ptr = acl_buf.as_mut_ptr().cast::<ACL>();
    // SAFETY: `acl_buf` is properly aligned and at least `acl_bytes` bytes long.
    if unsafe { InitializeAcl(acl_ptr, acl_bytes as u32, ACL_REVISION) } == 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `acl_ptr` was initialized above and has room for one `ACCESS_ALLOWED_ACE` + `user_sid`.
    if unsafe { AddAccessAllowedAce(acl_ptr, ACL_REVISION, FILE_ALL_ACCESS, user_sid) } == 0 {
        return Err(io::Error::last_os_error());
    }

    let mut sd = std::mem::MaybeUninit::<SECURITY_DESCRIPTOR>::zeroed();
    // SAFETY: initializing a stack-allocated `SECURITY_DESCRIPTOR`.
    if unsafe { InitializeSecurityDescriptor(sd.as_mut_ptr().cast(), SECURITY_DESCRIPTOR_REVISION) }
        == 0
    {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `sd` was initialized above; `acl_buf` stays alive across `CreateFileW`.
    if unsafe { SetSecurityDescriptorDacl(sd.as_mut_ptr().cast(), 1, acl_ptr, 0) } == 0 {
        return Err(io::Error::last_os_error());
    }
    // Block parent directory ACL inheritance so only the current user can read the file.
    // SAFETY: `sd` is an initialized absolute security descriptor.
    if unsafe {
        SetSecurityDescriptorControl(sd.as_mut_ptr().cast(), SE_DACL_PROTECTED, SE_DACL_PROTECTED)
    } == 0
    {
        return Err(io::Error::last_os_error());
    }

    let sa = SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: sd.as_mut_ptr().cast(),
        bInheritHandle: 0,
    };

    for attempt in 0..32u32 {
        let tmp = temp_name(target, attempt);
        let wide_path: Vec<u16> = tmp.as_os_str().encode_wide().chain([0]).collect();
        // SAFETY: `wide_path` is NUL-terminated and `sa` points to live `sd`/`acl_buf`.
        let handle = unsafe {
            CreateFileW(
                wide_path.as_ptr(),
                FILE_GENERIC_WRITE,
                0,
                &sa,
                CREATE_NEW,
                FILE_ATTRIBUTE_NORMAL | FILE_FLAG_OPEN_REPARSE_POINT,
                std::ptr::null_mut(),
            )
        };
        if handle == INVALID_HANDLE_VALUE {
            let err = unsafe { GetLastError() };
            if err == ERROR_FILE_EXISTS {
                continue;
            }
            return Err(io::Error::from_raw_os_error(err as i32));
        }
        // SAFETY: `handle` is a newly created valid Win32 file handle owned exclusively here.
        let file = unsafe { std::fs::File::from_raw_handle(handle.cast()) };
        return Ok((tmp, file));
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "failed to allocate private temp file",
    ))
}

#[cfg(windows)]
fn replace_file(tmp: &Path, target: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{
        MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
    };
    if let Ok(meta) = std::fs::symlink_metadata(target) {
        if is_link_or_reparse(&meta) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "refusing to replace a symbolic link or reparse point",
            ));
        }
    }
    let src: Vec<u16> = tmp.as_os_str().encode_wide().chain([0]).collect();
    let dst: Vec<u16> = target.as_os_str().encode_wide().chain([0]).collect();
    // SAFETY: both paths are NUL-terminated UTF-16 strings.
    if unsafe {
        MoveFileExW(
            src.as_ptr(),
            dst.as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(not(any(unix, windows)))]
fn create_private_temp(target: &Path) -> io::Result<(PathBuf, std::fs::File)> {
    for attempt in 0..32u32 {
        let tmp = temp_name(target, attempt);
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)
        {
            Ok(file) => return Ok((tmp, file)),
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(err),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "failed to allocate private temp file",
    ))
}

#[cfg(not(any(unix, windows)))]
fn replace_file(tmp: &Path, target: &Path) -> io::Result<()> {
    std::fs::rename(tmp, target)
}

#[cfg(test)]
mod private_file_tests {
    use super::write_private;

    #[cfg(unix)]
    #[test]
    fn an_export_is_readable_by_its_owner_alone() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("export.toml");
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
    }

    #[cfg(unix)]
    #[test]
    fn write_private_refuses_symlinks_and_preserves_hardlink_peers() {
        use std::os::unix::fs::symlink;
        let dir = tempfile::tempdir().unwrap();
        let real = dir.path().join("real.txt");
        let link = dir.path().join("link.txt");
        std::fs::write(&real, "keep").unwrap();
        symlink(&real, &link).unwrap();
        assert!(write_private(&link, b"secret").is_err());
        assert_eq!(std::fs::read_to_string(&real).unwrap(), "keep");

        let a = dir.path().join("a.txt");
        let b = dir.path().join("b.txt");
        std::fs::write(&a, "old").unwrap();
        std::fs::hard_link(&a, &b).unwrap();
        write_private(&a, b"new-secret").unwrap();
        assert_eq!(std::fs::read_to_string(&a).unwrap(), "new-secret");
        assert_eq!(std::fs::read_to_string(&b).unwrap(), "old");
    }

    #[cfg(windows)]
    #[test]
    fn windows_export_is_atomic_and_protected_to_current_user() {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Security::{
            AclSizeInformation, GetAclInformation, GetFileSecurityW, GetSecurityDescriptorDacl,
            ACL, ACL_SIZE_INFORMATION, DACL_SECURITY_INFORMATION,
        };
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("export.toml");
        std::fs::write(&path, "a longer older export").unwrap();
        write_private(&path, b"short").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "short");

        let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
        let mut needed = 0u32;
        unsafe {
            GetFileSecurityW(
                wide.as_ptr(),
                DACL_SECURITY_INFORMATION,
                std::ptr::null_mut(),
                0,
                &mut needed,
            );
        }
        assert!(needed > 0);
        let mut buf = vec![0u64; (needed as usize).div_ceil(std::mem::size_of::<u64>())];
        let ok = unsafe {
            GetFileSecurityW(
                wide.as_ptr(),
                DACL_SECURITY_INFORMATION,
                buf.as_mut_ptr().cast(),
                needed,
                &mut needed,
            )
        };
        assert_ne!(ok, 0);
        let mut present = 0;
        let mut dacl: *mut ACL = std::ptr::null_mut();
        let mut defaulted = 0;
        let ok = unsafe {
            GetSecurityDescriptorDacl(
                buf.as_mut_ptr().cast(),
                &mut present,
                &mut dacl,
                &mut defaulted,
            )
        };
        assert_ne!(ok, 0);
        assert_ne!(present, 0);
        assert!(!dacl.is_null());
        let mut info = ACL_SIZE_INFORMATION::default();
        let ok = unsafe {
            GetAclInformation(
                dacl,
                (&mut info as *mut ACL_SIZE_INFORMATION).cast(),
                std::mem::size_of::<ACL_SIZE_INFORMATION>() as u32,
                AclSizeInformation,
            )
        };
        assert_ne!(ok, 0);
        assert_eq!(info.AceCount, 1);
    }
}
