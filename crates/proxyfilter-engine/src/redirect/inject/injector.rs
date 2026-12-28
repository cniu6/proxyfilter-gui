//! Load the DLL into one process: the documented `LoadLibraryW` on a new thread
//! of that process, nothing more. Programs that refuse it are left alone.

use super::library::Library;
use super::pe;
use anyhow::{bail, ensure, Context, Result};
use std::os::windows::ffi::OsStrExt;
use std::path::PathBuf;
use windows::core::{Owned, BOOL};
use windows::Win32::Foundation::{HANDLE, WAIT_OBJECT_0};
use windows::Win32::Security::{GetTokenInformation, TokenIsAppContainer, TOKEN_QUERY};
use windows::Win32::System::Diagnostics::Debug::WriteProcessMemory;
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Module32FirstW, Module32NextW, MODULEENTRY32W, TH32CS_SNAPMODULE,
    TH32CS_SNAPMODULE32,
};
use windows::Win32::System::Memory::{
    VirtualAllocEx, VirtualFreeEx, MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_READWRITE,
};
use windows::Win32::System::Threading::{
    CreateRemoteThread, GetCurrentProcess, GetExitCodeThread, IsWow64Process, OpenProcess,
    OpenProcessToken, WaitForSingleObject, PROCESS_CREATE_THREAD, PROCESS_QUERY_INFORMATION,
    PROCESS_VM_OPERATION, PROCESS_VM_READ, PROCESS_VM_WRITE,
};

/// Why a process is left alone for good, as opposed to an error worth a retry.
pub(super) enum Skip {
    Packaged,
    Architecture,
}

pub(super) enum Outcome {
    Injected,
    Skipped(Skip),
}

/// Unknown before Windows 8, where there are no packaged apps.
fn packaged(process: HANDLE) -> bool {
    let mut token = HANDLE::default();
    // SAFETY: a live process handle; the token is owned below.
    if unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut token) }.is_err() {
        return false;
    }
    // SAFETY: a fresh token handle.
    let token = unsafe { Owned::new(token) };
    let mut flag = 0u32;
    let mut len = 0u32;
    // SAFETY: this class returns one 32-bit value.
    let read = unsafe {
        GetTokenInformation(
            *token,
            TokenIsAppContainer,
            Some(std::ptr::addr_of_mut!(flag).cast()),
            std::mem::size_of::<u32>() as u32,
            &mut len,
        )
    };
    read.is_ok() && flag != 0
}

fn wow64(process: HANDLE) -> Result<bool> {
    let mut flag = BOOL(0);
    // SAFETY: a live process handle and a valid output pointer.
    unsafe { IsWow64Process(process, &mut flag) }?;
    Ok(flag.as_bool())
}

/// The PE machine of a process on this computer.
fn machine_of(process: HANDLE) -> Result<u16> {
    // SAFETY: the pseudo handle of this process needs no close.
    let os_is_64 = cfg!(target_pointer_width = "64") || wow64(unsafe { GetCurrentProcess() })?;
    Ok(if os_is_64 && !wow64(process)? {
        pe::X64
    } else {
        pe::X86
    })
}

fn system_kernel32(machine: u16) -> PathBuf {
    let windows = std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    // From a 64-bit process, `SysWOW64` holds the 32-bit system files.
    let folder = if machine == pe::X86 && cfg!(target_pointer_width = "64") {
        "SysWOW64"
    } else {
        "System32"
    };
    windows.join(folder).join("kernel32.dll")
}

/// Where kernel32 is loaded in `pid`.
fn kernel32_base(pid: u32) -> Result<usize> {
    // SAFETY: the snapshot handle is owned and closed on drop.
    let snapshot = unsafe {
        Owned::new(CreateToolhelp32Snapshot(
            TH32CS_SNAPMODULE | TH32CS_SNAPMODULE32,
            pid,
        )?)
    };
    let mut entry = MODULEENTRY32W {
        dwSize: std::mem::size_of::<MODULEENTRY32W>() as u32,
        ..Default::default()
    };
    // SAFETY: `entry.dwSize` is set and the snapshot is live.
    let mut more = unsafe { Module32FirstW(*snapshot, &mut entry) }.is_ok();
    while more {
        let len = entry
            .szModule
            .iter()
            .position(|c| *c == 0)
            .unwrap_or(entry.szModule.len());
        if String::from_utf16_lossy(&entry.szModule[..len]).eq_ignore_ascii_case("kernel32.dll") {
            return Ok(entry.modBaseAddr as usize);
        }
        // SAFETY: as above.
        more = unsafe { Module32NextW(*snapshot, &mut entry) }.is_ok();
    }
    bail!("目标进程尚未加载 kernel32.dll")
}

/// The DLLs of this engine, one per architecture it can serve.
pub(super) struct Injector {
    libraries: Vec<(u16, Library, u32)>,
}

impl Injector {
    pub(super) fn open() -> Result<Self> {
        let mut libraries = Vec::new();
        let mut missing = None;
        let machines: &[u16] = if cfg!(target_pointer_width = "64") {
            &[pe::X64, pe::X86]
        } else {
            &[pe::X86]
        };
        for &machine in machines {
            let loaded = super::library::open(machine).and_then(|library| {
                let system = system_kernel32(machine);
                let file = std::fs::read(&system)
                    .with_context(|| format!("无法读取 {}", system.display()))?;
                let rva = pe::export_rva(&file, machine, "LoadLibraryW")
                    .context("kernel32.dll 里找不到 LoadLibraryW")?;
                Ok((machine, library, rva))
            });
            match loaded {
                Ok(entry) => libraries.push(entry),
                Err(err) => missing = Some(err),
            }
        }
        match missing {
            Some(err) if libraries.is_empty() => Err(err),
            _ => Ok(Self { libraries }),
        }
    }

    pub(super) fn inject(&self, pid: u32) -> Result<Outcome> {
        // SAFETY: the handle is owned and closed on drop.
        let process = unsafe {
            Owned::new(
                OpenProcess(
                    PROCESS_CREATE_THREAD
                        | PROCESS_QUERY_INFORMATION
                        | PROCESS_VM_OPERATION
                        | PROCESS_VM_READ
                        | PROCESS_VM_WRITE,
                    false,
                    pid,
                )
                .context("无法打开进程")?,
            )
        };
        if packaged(*process) {
            return Ok(Outcome::Skipped(Skip::Packaged));
        }
        let machine = machine_of(*process)?;
        let Some((_, library, rva)) = self.libraries.iter().find(|(m, ..)| *m == machine) else {
            return Ok(Outcome::Skipped(Skip::Architecture));
        };
        let entry = kernel32_base(pid)? + *rva as usize;
        load(*process, entry, &library.path)?;
        Ok(Outcome::Injected)
    }
}

fn load(process: HANDLE, entry: usize, dll: &std::path::Path) -> Result<()> {
    let path: Vec<u16> = dll.as_os_str().encode_wide().chain(Some(0)).collect();
    let size = path.len() * 2;
    // SAFETY: a plain read/write allocation in the target, freed below.
    let memory = unsafe {
        VirtualAllocEx(
            process,
            None,
            size,
            MEM_COMMIT | MEM_RESERVE,
            PAGE_READWRITE,
        )
    };
    ensure!(!memory.is_null(), "无法在目标进程里分配内存");
    let mut finished = true;
    let result = (|| {
        // SAFETY: `memory` holds `size` bytes and `path` is that long.
        unsafe { WriteProcessMemory(process, memory, path.as_ptr().cast(), size, None) }?;
        // SAFETY: `entry` is LoadLibraryW in the target, which takes one
        // pointer to a UTF-16 path, the signature a thread start has.
        let thread = unsafe {
            Owned::new(CreateRemoteThread(
                process,
                None,
                0,
                Some(std::mem::transmute::<
                    usize,
                    unsafe extern "system" fn(*mut core::ffi::c_void) -> u32,
                >(entry)),
                Some(memory),
                0,
                None,
            )?)
        };
        // SAFETY: a live thread handle.
        finished = unsafe { WaitForSingleObject(*thread, 5000) } == WAIT_OBJECT_0;
        ensure!(finished, "目标进程没有及时加载组件");
        let mut code = 0u32;
        // SAFETY: as above.
        unsafe { GetExitCodeThread(*thread, &mut code) }?;
        ensure!(code != 0, "目标进程拒绝加载组件");
        Ok(())
    })();
    // A thread still running may yet read the path: leave it allocated.
    if finished {
        // SAFETY: allocated above and no longer in use.
        let _ = unsafe { VirtualFreeEx(process, memory, 0, MEM_RELEASE) };
    }
    result
}
