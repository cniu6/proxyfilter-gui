//! Parent PIDs from one Toolhelp snapshot.
use super::{windows_peer, ProcessNode};
use std::collections::HashMap;
use std::mem::size_of;
use windows::core::Owned;
use windows::Win32::Foundation::FILETIME;
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Threading::{
    GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
};

/// When a process started, or `None` when it may not be opened.
fn started(pid: u32) -> Option<u64> {
    // SAFETY: the handle is owned and closed even when the query fails.
    let handle =
        unsafe { Owned::new(OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?) };
    let mut created = FILETIME::default();
    let mut unused = [FILETIME::default(); 3];
    let [exited, kernel, user] = &mut unused;
    // SAFETY: all four out-pointers live across the call.
    unsafe { GetProcessTimes(*handle, &mut created, exited, kernel, user).ok()? };
    Some((u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime))
}

/// Windows keeps the parent PID after the parent exits and then reuses the
/// number, so a "parent" that started later than its child is a stranger.
fn genuine_parent(parent: Option<u64>, child: Option<u64>) -> bool {
    match (parent, child) {
        (Some(parent), Some(child)) => parent <= child,
        _ => true,
    }
}

pub(super) fn nodes() -> Vec<ProcessNode> {
    // SAFETY: a read-only snapshot whose handle is owned.
    let Ok(snapshot) = (unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }) else {
        return Vec::new();
    };
    // SAFETY: the handle was just created and is closed exactly once.
    let snapshot = unsafe { Owned::new(snapshot) };
    let mut entry = PROCESSENTRY32W {
        dwSize: size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    let mut nodes = Vec::new();
    // SAFETY: `entry` is initialised with its size and outlives both calls.
    let mut more = unsafe { Process32FirstW(*snapshot, &mut entry) }.is_ok();
    while more {
        // PID 0 is the idle pseudo-process.
        if entry.th32ProcessID != 0 {
            let end = entry
                .szExeFile
                .iter()
                .position(|c| *c == 0)
                .unwrap_or(entry.szExeFile.len());
            let listed = String::from_utf16_lossy(&entry.szExeFile[..end]);
            let (name, path) = match windows_peer::query_pid(entry.th32ProcessID) {
                Some(info) => (info.name, info.path),
                None => (listed, String::new()),
            };
            if !name.is_empty() {
                nodes.push(ProcessNode {
                    pid: entry.th32ProcessID,
                    parent: entry.th32ParentProcessID,
                    name,
                    path,
                });
            }
        }
        // SAFETY: as above.
        more = unsafe { Process32NextW(*snapshot, &mut entry) }.is_ok();
    }
    let times: HashMap<u32, Option<u64>> = nodes.iter().map(|n| (n.pid, started(n.pid))).collect();
    for node in &mut nodes {
        let known = |pid: u32| times.get(&pid).copied().flatten();
        if !genuine_parent(known(node.parent), known(node.pid)) {
            node.parent = 0;
        }
    }
    nodes
}

#[cfg(test)]
mod tests {
    use super::genuine_parent;

    #[test]
    fn a_reused_parent_pid_is_rejected() {
        assert!(genuine_parent(Some(10), Some(20)));
        assert!(!genuine_parent(Some(30), Some(20)));
        assert!(genuine_parent(None, Some(20)));
    }
}
