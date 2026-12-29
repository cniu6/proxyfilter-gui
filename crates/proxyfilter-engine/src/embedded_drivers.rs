//! Materialize only the requested Windows runtime. The device owns its files
//! until after the native library has been released, including on failed opens.
use parking_lot::Mutex;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

#[cfg(test)]
mod tests;

use windows::Win32::Foundation::HMODULE;

/// Process-wide cache of loaded driver libraries so rapid stop/start cycles do
/// not churn temp extraction directories or race Windows kernel service removal.
static LOADED: Mutex<Option<HashMap<String, Arc<DriverLibrary>>>> = Mutex::new(None);

/// Release cached driver libraries on process shutdown once all engines stop.
pub fn unload_cached_drivers() {
    if let Some(map) = LOADED.lock().take() {
        drop(map);
    }
}

/// Own the module before resolving its exports. On every failure path the DLL
/// unloads before the directory and its read locks are released.
pub(crate) struct DriverLibrary {
    pub(crate) module: HMODULE,
    _files: RuntimeFiles,
}

// SAFETY: `HMODULE` is an immutable DLL base handle read across threads and freed
// once when the final `Arc<DriverLibrary>` drops.
unsafe impl Send for DriverLibrary {}
unsafe impl Sync for DriverLibrary {}

impl DriverLibrary {
    pub(crate) fn load(name: &str) -> anyhow::Result<Arc<Self>> {
        if let Some(cached) = LOADED.lock().as_ref().and_then(|m| m.get(name)).cloned() {
            return Ok(cached);
        }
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
        let lib = Arc::new(Self {
            module,
            _files: files,
        });
        let mut cache = LOADED.lock();
        let entry = cache
            .get_or_insert_with(HashMap::new)
            .entry(name.to_owned())
            .or_insert_with(|| Arc::clone(&lib));
        Ok(Arc::clone(entry))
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

pub(crate) struct RuntimeFiles {
    dll: PathBuf,
    // Drop read locks before the private directory. Rust does not drop statics on exit.
    _locks: Vec<std::fs::File>,
    _dir: Option<tempfile::TempDir>,
}

/// A copy of an installer in a fresh directory only administrators can write,
/// locked until the returned files are dropped.
pub(crate) fn staged_installer(
    name: &str,
    bytes: &[u8],
) -> anyhow::Result<(PathBuf, RuntimeFiles)> {
    let dir = tempfile::Builder::new()
        .prefix("proxyfilter-setup-")
        .tempdir()?;
    protect(dir.path())?;
    let files = RuntimeFiles::stage(dir, &[(name, bytes)])?;
    Ok((files.dll.clone(), files))
}

/// Pinned SHA-256 digests for supported signed Windows runtime binaries.
#[cfg(not(proxyfilter_embedded_drivers))]
fn pinned_driver_sha256(arch: &str, filename: &str) -> Option<&'static str> {
    match (arch, filename) {
        ("amd64", "wintun.dll") => {
            Some("E5DA8447DC2C320EDC0FC52FA01885C103DE8C118481F683643CACC3220DAFCE")
        }
        ("arm64", "wintun.dll") => {
            Some("F7BA89005544BE9D85231A9E0D5F23B2D15B3311667E2DAD0DEBD344918A3F80")
        }
        ("x86", "wintun.dll") => {
            Some("D694FA46AB4CFEBCB2632D094C7AA97278EEF2F8052438621766D863AE98A931")
        }
        ("amd64", "WinDivert.dll") => {
            Some("C1E060EE19444A259B2162F8AF0F3FE8C4428A1C6F694DCE20DE194AC8D7D9A2")
        }
        ("amd64", "WinDivert64.sys") => {
            Some("8DA085332782708D8767BCACE5327A6EC7283C17CFB85E40B03CD2323A90DDC2")
        }
        ("x86", "WinDivert.dll") => {
            Some("A321649090C21AAA7529CE5D019D242B1D5F2A2AFF04BC3224DB409641604A83")
        }
        ("x86", "WinDivert32.sys") => {
            Some("2F43F4251BE4D72DD56C91BF6CCE475D379EB9BA6C4DDA2BE3022EA633D5E807")
        }
        _ => None,
    }
}

/// Open `path` without following reparse points, hold a read-only share lock so
/// it cannot be replaced before `LoadLibraryExW`, and verify its pinned SHA-256.
#[cfg(not(proxyfilter_embedded_drivers))]
fn open_and_verify_pinned(
    path: &std::path::Path,
    expected_hex: &str,
) -> anyhow::Result<std::fs::File> {
    use anyhow::ensure;
    use std::fs::OpenOptions;
    use std::io::Read;
    use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ,
    };
    let mut file = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    let meta = file.metadata()?;
    ensure!(
        meta.is_file() && (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) == 0,
        "driver path must be a regular non-reparse file"
    );
    let mut ctx = ring::digest::Context::new(&ring::digest::SHA256);
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        ctx.update(&buf[..n]);
    }
    let digest = ctx.finish();
    let actual: String = digest.as_ref().iter().map(|b| format!("{b:02X}")).collect();
    ensure!(
        actual.eq_ignore_ascii_case(expected_hex),
        "driver SHA-256 verification failed"
    );
    Ok(file)
}

impl RuntimeFiles {
    #[cfg(not(proxyfilter_embedded_drivers))]
    fn open(name: &str) -> anyhow::Result<Self> {
        use crate::os_compat::{driver_arch_dir, locate_runtime_binary, windivert_sys_name};
        use anyhow::{ensure, Context};
        let arch = driver_arch_dir();
        let expected_dll = pinned_driver_sha256(arch, name).context("unsupported driver binary")?;
        let dll = locate_runtime_binary(name, None).context("missing driver")?;
        let dll = std::path::absolute(dll)?;
        let mut locks = Vec::new();
        locks.push(open_and_verify_pinned(&dll, expected_dll)?);
        if name == "WinDivert.dll" {
            let sys_name = windivert_sys_name();
            let expected_sys =
                pinned_driver_sha256(arch, sys_name).context("unsupported companion driver")?;
            let sys_path = dll.with_file_name(sys_name);
            ensure!(sys_path.is_file(), "missing companion driver");
            locks.push(open_and_verify_pinned(&sys_path, expected_sys)?);
        }
        Ok(Self {
            dll,
            _locks: locks,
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
