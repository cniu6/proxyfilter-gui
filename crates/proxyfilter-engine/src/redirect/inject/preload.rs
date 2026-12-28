//! Starting a program with the library preloaded, for `proxyfilter run`. A
//! program the library cannot get into is refused, not run unrouted.

use super::protocol::SOCKET_NAME;
use anyhow::{ensure, Context, Result};
use std::ffi::{OsStr, OsString};
use std::fmt;
use std::os::linux::net::SocketAddrExt;
use std::os::unix::net::{SocketAddr, UnixStream};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

const FILE: &str = "libproxyfilter_hook.so";

/// Why a program was not started. The caller words it for the user.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunRefusal {
    EngineNotRunning,
    NoLibrary,
    Static,
    OtherArch,
    /// Set-user-ID or set-group-ID: the loader ignores `LD_PRELOAD`.
    Privileged,
    /// Go calls the kernel itself, not the C library.
    Go,
}

impl fmt::Display for RunRefusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::EngineNotRunning => "进程注入引擎没有在运行",
            Self::NoLibrary => "缺少注入组件 libproxyfilter_hook.so",
            Self::Static => "静态链接的程序无法注入",
            Self::OtherArch => "另一种架构的程序无法注入",
            Self::Privileged => "带 setuid/setgid 的程序无法注入",
            Self::Go => "Go 程序不经过系统 C 库，无法注入",
        })
    }
}

impl std::error::Error for RunRefusal {}

#[cfg(proxyfilter_embedded_hook)]
const EMBEDDED: Option<&[u8]> = Some(include_bytes!(concat!(env!("OUT_DIR"), "/hook_linux.so")));
#[cfg(not(proxyfilter_embedded_hook))]
const EMBEDDED: Option<&[u8]> = None;

fn beside_exe() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let path = exe.parent()?.join(FILE);
    path.is_file().then_some(path)
}

/// Whether the library can be had, without writing anything.
pub(crate) fn available() -> bool {
    EMBEDDED.is_some() || beside_exe().is_some()
}

/// Write the built-in copy where this user's programs can load it.
fn extract(bytes: &[u8]) -> Result<PathBuf> {
    use ring::digest::{digest, SHA256};
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    let tag: String = digest(&SHA256, bytes).as_ref()[..8]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let base = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| Path::new(&home).join(".cache")))
        .filter(|base| base.is_absolute())
        .context("找不到缓存目录（HOME 未设置）")?;
    let dir = base.join("proxyfilter").join("hook").join(tag);
    let path = dir.join(FILE);
    if !std::fs::read(&path).is_ok_and(|found| found == bytes) {
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&dir)?;
        // Replace in one step: a running program may have the old file mapped.
        let fresh = dir.join(format!("{FILE}.{}", std::process::id()));
        std::fs::write(&fresh, bytes)?;
        std::fs::set_permissions(&fresh, std::fs::Permissions::from_mode(0o700))?;
        std::fs::rename(&fresh, &path)?;
    }
    Ok(path)
}

fn library() -> Result<PathBuf> {
    match EMBEDDED {
        Some(bytes) => extract(bytes),
        None => Ok(beside_exe().ok_or(RunRefusal::NoLibrary)?),
    }
}

/// Where a bare program name would be found, as the shell looks.
fn resolve(program: &OsStr) -> Option<PathBuf> {
    if program.to_string_lossy().contains('/') {
        return Some(program.into());
    }
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|dir| dir.join(program))
        .find(|p| p.is_file())
}

fn u16_at(data: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(data.get(at..at + 2)?.try_into().ok()?))
}

fn u64_at(data: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_le_bytes(data.get(at..at + 8)?.try_into().ok()?))
}

/// Whether an ELF note segment carries Go's build note.
fn go_note(mut notes: &[u8]) -> bool {
    let word = |d: &[u8], at: usize| {
        d.get(at..at + 4)
            .and_then(|b| b.try_into().ok())
            .map(|b| u32::from_le_bytes(b) as usize)
    };
    while let (Some(name), Some(desc)) = (word(notes, 0), word(notes, 4)) {
        if name == 4 && notes.get(12..16) == Some(b"Go\0\0") {
            return true;
        }
        let next = 12usize
            .saturating_add(name.saturating_add(3) & !3)
            .saturating_add(desc.saturating_add(3) & !3);
        match notes.get(next..) {
            Some(rest) => notes = rest,
            None => break,
        }
    }
    false
}

/// Why the library cannot get into the ELF image `data`; `None` when it can, or
/// when this is not an ELF file (a script, whose interpreter is loaded).
fn refusal(data: &[u8]) -> Option<RunRefusal> {
    const INTERPRETER: u32 = 3;
    const NOTE: u32 = 4;
    if data.get(..4) != Some(b"\x7fELF") {
        return None;
    }
    // The machine this program, and so the library, was built for.
    let machine = if cfg!(target_arch = "x86_64") {
        62
    } else if cfg!(target_arch = "aarch64") {
        183
    } else {
        return None;
    };
    if data.get(4) != Some(&2) || u16_at(data, 18) != Some(machine) {
        return Some(RunRefusal::OtherArch);
    }
    let table = usize::try_from(u64_at(data, 32)?).ok()?;
    let entry = usize::from(u16_at(data, 54)?);
    let count = usize::from(u16_at(data, 56)?);
    let mut dynamic = false;
    for i in 0..count {
        let at = table.checked_add(i * entry)?;
        let kind = u32::from_le_bytes(data.get(at..at + 4)?.try_into().ok()?);
        dynamic |= kind == INTERPRETER;
        if kind == NOTE {
            let start = usize::try_from(u64_at(data, at + 8)?).ok()?;
            let size = usize::try_from(u64_at(data, at + 32)?).ok()?;
            let notes = data.get(start..start.saturating_add(size).min(data.len()));
            if notes.is_some_and(go_note) {
                return Some(RunRefusal::Go);
            }
        }
    }
    (!dynamic).then_some(RunRefusal::Static)
}

/// The loader drops `LD_PRELOAD` when running a program changes who it is.
fn privileged(path: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    let (uid, gid) = unsafe { (libc::getuid(), libc::getgid()) };
    (meta.mode() & 0o4000 != 0 && meta.uid() != uid)
        || (meta.mode() & 0o2000 != 0 && meta.gid() != gid)
}

fn engine_running() -> bool {
    SocketAddr::from_abstract_name(SOCKET_NAME)
        .and_then(|name| UnixStream::connect_addr(&name))
        .is_ok()
}

/// Replace this process with `command`, its TCP connections routed by the
/// running engine. Returns only when that is not possible, with a
/// [`RunRefusal`] or the system's error.
pub fn run(command: &[OsString]) -> Result<()> {
    let (program, args) = command.split_first().context("缺少要运行的程序")?;
    ensure!(engine_running(), RunRefusal::EngineNotRunning);
    let path =
        resolve(program).ok_or_else(|| std::io::Error::from(std::io::ErrorKind::NotFound))?;
    // Headers are at the start; a program too large to read whole is still read.
    let mut head = vec![0u8; 65_536];
    let read = std::fs::File::open(&path)
        .and_then(|mut file| std::io::Read::read(&mut file, &mut head))
        .with_context(|| format!("无法读取 {}", path.display()))?;
    head.truncate(read);
    if let Some(why) = refusal(&head) {
        return Err(why.into());
    }
    ensure!(!privileged(&path), RunRefusal::Privileged);
    let library = library()?;
    // `LD_PRELOAD` separates entries with spaces and colons.
    ensure!(
        !library.to_string_lossy().contains([' ', ':']),
        "注入组件的路径含空格或冒号，系统无法预加载：{}",
        library.display()
    );
    let mut preload = library.into_os_string();
    if let Some(others) = std::env::var_os("LD_PRELOAD").filter(|v| !v.is_empty()) {
        preload.push(" ");
        preload.push(others);
    }
    let error = Command::new(&path)
        .args(args)
        .env("LD_PRELOAD", preload)
        .exec();
    Err(error).with_context(|| format!("无法启动 {}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn elf(class: u8, segments: &[u32]) -> Vec<u8> {
        let machine: u16 = if cfg!(target_arch = "aarch64") {
            183
        } else {
            62
        };
        let mut data = vec![0u8; 64 + segments.len() * 56];
        data[..4].copy_from_slice(b"\x7fELF");
        data[4] = class;
        data[18..20].copy_from_slice(&machine.to_le_bytes());
        data[32..40].copy_from_slice(&64u64.to_le_bytes());
        data[54..56].copy_from_slice(&56u16.to_le_bytes());
        data[56..58].copy_from_slice(&(segments.len() as u16).to_le_bytes());
        for (i, kind) in segments.iter().enumerate() {
            data[64 + i * 56..68 + i * 56].copy_from_slice(&kind.to_le_bytes());
        }
        data
    }

    #[test]
    fn only_dynamic_programs_of_this_architecture_are_preloadable() {
        assert!(refusal(&elf(2, &[1, 3])).is_none());
        assert_eq!(refusal(&elf(2, &[1])), Some(RunRefusal::Static));
        assert_eq!(refusal(&elf(1, &[3])), Some(RunRefusal::OtherArch));
        assert!(refusal(b"#!/bin/sh\n").is_none());

        // A dynamically linked Go program: an interpreter and Go's note.
        let mut go = elf(2, &[3, 4]);
        let start = go.len() as u64;
        go.extend_from_slice(&[4, 0, 0, 0, 4, 0, 0, 0, 4, 0, 0, 0]);
        go.extend_from_slice(b"Go\0\0abcd");
        go[64 + 56 + 8..64 + 56 + 16].copy_from_slice(&start.to_le_bytes());
        go[64 + 56 + 32..64 + 56 + 40].copy_from_slice(&20u64.to_le_bytes());
        assert_eq!(refusal(&go), Some(RunRefusal::Go));
    }
}
