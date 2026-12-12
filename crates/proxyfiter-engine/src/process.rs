use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunningProcessInfo {
    pub pid: u32,
    pub name: String,
    pub path: String,
    pub is_proxy_core: bool,
}

const KNOWN_PROXY_CORES: &[&str] = &[
    "xray.exe",
    "v2ray.exe",
    "sing-box.exe",
    "mihomo.exe",
    "clash.exe",
    "clash-verge-service.exe",
    "ss-local.exe",
    "naive.exe",
    "dnscrypt-proxy.exe",
];

/// Read current process WorkingSet memory in KB (matches Task Manager memory column).
pub fn current_process_rss_kb() -> u64 {
    #[cfg(target_os = "windows")]
    {
        use windows::Win32::System::ProcessStatus::{
            GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS,
        };
        use windows::Win32::System::Threading::GetCurrentProcess;

        let mut counters = PROCESS_MEMORY_COUNTERS::default();
        let cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
        let ok = unsafe { GetProcessMemoryInfo(GetCurrentProcess(), &mut counters, cb) };
        if ok.is_ok() {
            return (counters.WorkingSetSize / 1024) as u64;
        }
    }
    0
}

/// Enumerate active deduplicated processes on the system.
pub fn list_running_processes() -> Vec<RunningProcessInfo> {
    #[cfg(target_os = "windows")]
    {
        if let Ok(list) = list_windows_processes() {
            if !list.is_empty() {
                return list;
            }
        }
    }
    vec![RunningProcessInfo {
        pid: std::process::id(),
        name: "proxyfiter.exe".to_string(),
        path: String::new(),
        is_proxy_core: false,
    }]
}

#[cfg(target_os = "windows")]
fn list_windows_processes() -> anyhow::Result<Vec<RunningProcessInfo>> {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::ProcessStatus::EnumProcesses;
    use windows::Win32::System::Threading::{
        OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
        QueryFullProcessImageNameW,
    };
    use windows::core::PWSTR;

    let mut pids = vec![0u32; 2048];
    let mut bytes_returned: u32 = 0;
    unsafe {
        EnumProcesses(
            pids.as_mut_ptr(),
            (pids.len() * std::mem::size_of::<u32>()) as u32,
            &mut bytes_returned,
        )?;
    }
    let count = (bytes_returned as usize) / std::mem::size_of::<u32>();
    pids.truncate(count);

    let mut by_name: HashMap<String, RunningProcessInfo> = HashMap::new();
    let mut buf = [0u16; 512];

    for pid in pids {
        if pid == 0 {
            continue;
        }
        let Ok(handle) = (unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) })
        else {
            continue;
        };
        let mut len = buf.len() as u32;
        let ok = unsafe {
            QueryFullProcessImageNameW(
                handle,
                PROCESS_NAME_WIN32,
                PWSTR(buf.as_mut_ptr()),
                &mut len,
            )
        };
        unsafe {
            let _ = CloseHandle(handle);
        }
        if ok.is_err() || len == 0 {
            continue;
        }
        let path = String::from_utf16_lossy(&buf[..len as usize]);
        let name = path
            .rsplit(['\\', '/'])
            .next()
            .unwrap_or(&path)
            .to_string();
        let lower = name.to_ascii_lowercase();
        let is_proxy_core = KNOWN_PROXY_CORES.iter().any(|k| *k == lower);

        by_name.entry(lower).or_insert(RunningProcessInfo {
            pid,
            name,
            path,
            is_proxy_core,
        });
    }

    let mut list: Vec<_> = by_name.into_values().collect();
    list.sort_by(|a, b| {
        b.is_proxy_core
            .cmp(&a.is_proxy_core)
            .then_with(|| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()))
    });
    Ok(list)
}
