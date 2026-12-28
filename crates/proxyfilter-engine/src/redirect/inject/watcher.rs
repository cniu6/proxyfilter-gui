//! Look for programs the rules name and hook each one once.

use super::injector::{Injector, Outcome, Skip};
use super::targets;
use crate::EngineContext;
use arc_swap::ArcSwap;
use proxyfilter_core::{MemLogCategory, MemLogLevel};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use windows::core::Owned;
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};

/// How often new processes are looked for: connections a program opens in this
/// gap go out as they would without the engine.
const SCAN: Duration = Duration::from_millis(200);
/// A process that just started may not be ready to load anything yet.
const TRIES: u8 = 10;

fn processes() -> Vec<(u32, String)> {
    // SAFETY: the snapshot handle is owned and closed on drop.
    let Ok(snapshot) = (unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }) else {
        return Vec::new();
    };
    // SAFETY: as above.
    let snapshot = unsafe { Owned::new(snapshot) };
    let mut entry = PROCESSENTRY32W {
        dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    let mut found = Vec::new();
    // SAFETY: `entry.dwSize` is set and the snapshot is live.
    let mut more = unsafe { Process32FirstW(*snapshot, &mut entry) }.is_ok();
    while more {
        let len = entry
            .szExeFile
            .iter()
            .position(|c| *c == 0)
            .unwrap_or(entry.szExeFile.len());
        found.push((
            entry.th32ProcessID,
            String::from_utf16_lossy(&entry.szExeFile[..len]),
        ));
        // SAFETY: as above.
        more = unsafe { Process32NextW(*snapshot, &mut entry) }.is_ok();
    }
    found
}

enum State {
    Done,
    Failed(u8),
}

pub(super) fn run(injector: Injector, ctx: Arc<ArcSwap<EngineContext>>, stop: Arc<AtomicBool>) {
    let own = std::process::id();
    let mut seen: HashMap<(u32, String), State> = HashMap::new();
    while !stop.load(Ordering::Acquire) {
        let ctx = ctx.load_full();
        let patterns = targets::patterns(ctx.rules.snapshot().rules());
        let alive = processes();
        // A process ID that is gone may be given to a new program.
        let ids: std::collections::HashSet<u32> = alive.iter().map(|(pid, _)| *pid).collect();
        seen.retain(|(pid, _), _| ids.contains(pid));
        for (pid, name) in alive {
            if stop.load(Ordering::Acquire) {
                return;
            }
            let key = (pid, name);
            if pid == own
                || pid == 0
                || matches!(seen.get(&key), Some(State::Done | State::Failed(TRIES..)))
            {
                continue;
            }
            // Path patterns need the full path; name patterns do not.
            let needs_path = patterns.iter().any(|p| p.contains(['/', '\\']));
            let info = needs_path
                .then(|| crate::process::process_by_pid(pid, ""))
                .flatten();
            let path = info.as_ref().map_or("", |i| i.path.as_str());
            if !targets::wanted(&patterns, &key.1, path) {
                continue;
            }
            // A proxy core hooked into its own relay would loop.
            if crate::process::process_by_pid(pid, "").is_some_and(|i| i.is_proxy_core) {
                seen.insert(key, State::Done);
                continue;
            }
            let logs = ctx.telemetry.mem_logs();
            let state = match injector.inject(pid) {
                Ok(Outcome::Injected) => {
                    logs.push(
                        MemLogLevel::Info,
                        MemLogCategory::Engine,
                        "inject",
                        format!("Hooked {} (PID {pid})", key.1),
                    );
                    State::Done
                }
                Ok(Outcome::Skipped(why)) => {
                    let why = match why {
                        Skip::Packaged => "it is a packaged app",
                        Skip::Architecture => "no component for its architecture",
                    };
                    logs.push(
                        MemLogLevel::Warn,
                        MemLogCategory::Engine,
                        "inject",
                        format!("Not hooking {} (PID {pid}): {why}", key.1),
                    );
                    State::Done
                }
                Err(err) => {
                    let tries = match seen.get(&key) {
                        Some(State::Failed(n)) => n + 1,
                        _ => 1,
                    };
                    if tries == TRIES {
                        logs.push(
                            MemLogLevel::Warn,
                            MemLogCategory::Engine,
                            "inject",
                            format!("Cannot hook {} (PID {pid}): {err}", key.1),
                        );
                    }
                    State::Failed(tries)
                }
            };
            seen.insert(key, state);
        }
        std::thread::sleep(SCAN);
    }
}
