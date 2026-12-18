//! Materialize only the requested Windows runtime. The device owns its files
//! until after the native library has been released, including on failed opens.
use std::path::PathBuf;

#[cfg(test)]
mod tests;

use windows::Win32::Foundation::HMODULE;

/// Own the module before resolving its exports. On every failure path the DLL
/// unloads before the directory and its read locks are released.
pub(crate) struct DriverLibrary {
    pub(crate) module: HMODULE,
    _files: RuntimeFiles,
}

impl DriverLibrary {
    pub(crate) fn load(name: &str) -> anyhow::Result<Self> {
        use std::os::windows::ffi::OsStrExt;
        use windows::core::PCWSTR;
        use windows::Win32::System::LibraryLoader::{
            LoadLibraryExW, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32,
        };
        let files = RuntimeFiles::open(name)?;
        let wide: Vec<_> = files.dll.as_os_str().encode_wide().chain(Some(0)).collect();
        // SAFETY: absolute, NUL-terminated path. Resolve dependencies only
        // beside the selected library or in the operating system directory.
        let module = unsafe {
            LoadLibraryExW(
                PCWSTR(wide.as_ptr()),
                None,
                LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32,
            )
        }?;
        Ok(Self {
            module,
            _files: files,
        })
    }
}

impl Drop for DriverLibrary {
    fn drop(&mut self) {
        // SAFETY: the owned module is valid until this single release.
        unsafe {
            let _ = windows::Win32::Foundation::FreeLibrary(self.module);
        }
    }
}

struct RuntimeFiles {
    dll: PathBuf,
    // Drop read locks before the private directory. Rust does not drop statics on exit.
    #[cfg(any(test, proxyfilter_embedded_drivers))]
    _locks: Vec<std::fs::File>,
    #[cfg(any(test, proxyfilter_embedded_drivers))]
    _dir: Option<tempfile::TempDir>,
}

impl RuntimeFiles {
    #[cfg(not(proxyfilter_embedded_drivers))]
    fn open(name: &str) -> anyhow::Result<Self> {
        use crate::os_compat::{locate_runtime_binary, windivert_sys_name};
        use anyhow::{ensure, Context};
        let dll = locate_runtime_binary(name, None).context("missing driver")?;
        if name == "WinDivert.dll" {
            ensure!(
                dll.with_file_name(windivert_sys_name()).is_file(),
                "missing companion driver"
            );
        }
        Ok(Self {
            dll: std::path::absolute(dll)?,
            #[cfg(test)]
            _locks: Vec::new(),
            #[cfg(test)]
            _dir: None,
        })
    }

    #[cfg(proxyfilter_embedded_drivers)]
    fn open(name: &str) -> anyhow::Result<Self> {
        const TUN: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/embedded_wintun.dll"));
        const DIVERT: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/embedded_windivert.dll"));
        const SYS: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/embedded_windivert64.sys"));
        // Use a fresh directory for each device. Do not search for fallback DLLs.
        let dir = tempfile::Builder::new()
            .prefix("proxyfilter-runtime-")
            .tempdir()?;
        protect(dir.path())?;
        match name {
            "wintun.dll" => Self::stage(dir, &[("wintun.dll", TUN)]),
            "WinDivert.dll" => {
                Self::stage(dir, &[("WinDivert.dll", DIVERT), ("WinDivert64.sys", SYS)])
            }
            _ => anyhow::bail!("unknown driver"),
        }
    }

    #[cfg(any(test, proxyfilter_embedded_drivers))]
    fn stage(dir: tempfile::TempDir, files: &[(&str, &[u8])]) -> anyhow::Result<Self> {
        use anyhow::ensure;
        use std::fs::{File, OpenOptions};
        use std::io::{Read, Write};
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ,
        };
        let mut locks = Vec::new();
        for &(name, bytes) in files {
            let path = dir.path().join(name);
            File::create_new(&path)?.write_all(bytes)?;
            // Hold the verified files open without write or delete sharing while
            // Windows resolves their names, including WinDivert's sibling SYS.
            let mut locked = OpenOptions::new()
                .read(true)
                .share_mode(FILE_SHARE_READ)
                .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
                .open(&path)?;
            let meta = locked.metadata()?;
            ensure!(
                meta.is_file() && meta.len() == bytes.len() as u64,
                "invalid driver"
            );
            let mut content = Vec::with_capacity(bytes.len());
            locked.read_to_end(&mut content)?;
            ensure!(content == bytes, "driver verification failed");
            locks.push(locked);
        }
        Ok(Self {
            dll: dir.path().join(files[0].0),
            _locks: locks,
            _dir: Some(dir),
        })
    }
}

/// Device creation requires elevation. Restrict the directory and its children
/// to administrators and SYSTEM before writing any executable bytes.
#[cfg(proxyfilter_embedded_drivers)]
fn protect(path: &std::path::Path) -> std::io::Result<()> {
    use std::{io, os::windows::ffi::OsStrExt, ptr::null_mut};
    use windows_sys::Win32::{
        Foundation::LocalFree,
        Security::{
            Authorization::{
                ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
            },
            SetFileSecurityW, DACL_SECURITY_INFORMATION, PROTECTED_DACL_SECURITY_INFORMATION,
        },
    };
    let name: Vec<_> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let acl = windows_sys::core::w!("D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)");
    let mut sd = null_mut();
    // SAFETY: both strings are NUL-terminated. The API allocates the descriptor
    // on success and we free it after the last call that borrows it.
    unsafe {
        if ConvertStringSecurityDescriptorToSecurityDescriptorW(
            acl,
            SDDL_REVISION_1,
            &mut sd,
            null_mut(),
        ) == 0
        {
            return Err(io::Error::last_os_error());
        }
        let flags = DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION;
        let result = if SetFileSecurityW(name.as_ptr(), flags, sd) == 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        };
        LocalFree(sd);
        result
    }
}
