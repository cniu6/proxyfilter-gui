//! Where the DLL comes from. A packaged build carries both architectures inside
//! the program and writes them out on first use; a development build reads them
//! from `hook\<arch>\` beside the executable. The file stays open while the
//! engine runs, so no other program can swap it between check and load.

use super::pe;
use anyhow::{Context, Result};
use std::fs::File;
use std::io::Read;
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

const FILE: &str = "proxyfilter_hook.dll";
const FILE_SHARE_READ: u32 = 1;

#[cfg(proxyfilter_embedded_hook)]
const EMBEDDED: [(u16, &[u8]); 2] = [
    (
        pe::X64,
        include_bytes!(concat!(env!("OUT_DIR"), "/hook_x64.dll")),
    ),
    (
        pe::X86,
        include_bytes!(concat!(env!("OUT_DIR"), "/hook_x86.dll")),
    ),
];
#[cfg(not(proxyfilter_embedded_hook))]
const EMBEDDED: [(u16, &[u8]); 0] = [];

fn arch(machine: u16) -> &'static str {
    if machine == pe::X64 {
        "x64"
    } else {
        "x86"
    }
}

pub(super) struct Library {
    pub path: PathBuf,
    _lock: File,
}

fn locked(path: &Path) -> Result<(File, Vec<u8>)> {
    let mut file = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(path)
        .with_context(|| format!("无法打开 {}", path.display()))?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    Ok((file, bytes))
}

fn extract(machine: u16, bytes: &[u8]) -> Result<Library> {
    use ring::digest::{digest, SHA256};
    let tag: String = digest(&SHA256, bytes).as_ref()[..8]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    let dir = base
        .join("ProxyFilterGUI")
        .join("hook")
        .join(tag)
        .join(arch(machine));
    let path = dir.join(FILE);
    if !std::fs::read(&path).is_ok_and(|found| found == bytes) {
        std::fs::create_dir_all(&dir)?;
        std::fs::write(&path, bytes).with_context(|| format!("无法写入 {}", path.display()))?;
    }
    let (lock, found) = locked(&path)?;
    anyhow::ensure!(found == bytes, "注入组件在写出后被改动：{}", path.display());
    Ok(Library { path, _lock: lock })
}

fn beside_exe(machine: u16) -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let path = exe.parent()?.join("hook").join(arch(machine)).join(FILE);
    path.is_file().then_some(path)
}

/// Whether a DLL for `machine` can be had, without writing anything.
pub(crate) fn available(machine: u16) -> bool {
    EMBEDDED.iter().any(|(m, _)| *m == machine) || beside_exe(machine).is_some()
}

pub(super) fn open(machine: u16) -> Result<Library> {
    if let Some((_, bytes)) = EMBEDDED.iter().find(|(m, _)| *m == machine) {
        return extract(machine, bytes);
    }
    let path = beside_exe(machine)
        .with_context(|| format!("缺少注入组件 hook\\{}\\{FILE}", arch(machine)))?;
    let (lock, _) = locked(&path)?;
    Ok(Library { path, _lock: lock })
}
