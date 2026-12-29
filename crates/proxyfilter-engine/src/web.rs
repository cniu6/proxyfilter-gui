//! The queries of this crate as the web console's page asks them: the server
//! that sent the page runs them on its computer and answers.

use crate::connections::ConnectionTable;
use crate::os_compat::{
    Dependency, EngineReadiness, HostCompat, HostEnvironment, InstallError, InstallProgress,
    PackageManager,
};
use crate::process::{ProcessNode, RunningProcessInfo};
use crate::EngineDescriptor;
use parking_lot::RwLock;
use proxyfilter_core::{EngineMode, NetworkInterfaceInfo};
use serde::de::DeserializeOwned;
use serde_json::{json, Value};
use std::future::Future;
use std::path::Path;
use std::pin::Pin;
use std::sync::{LazyLock, OnceLock};

/// Sends one query and returns the server's answer.
pub type Ask = fn(&str, Value) -> anyhow::Result<Value>;
/// Sends one query asynchronously without blocking the browser main thread.
pub type AskAsync =
    fn(&str, Value) -> Pin<Box<dyn Future<Output = anyhow::Result<Value>> + Send>>;

static ASK: OnceLock<Ask> = OnceLock::new();
static ASK_ASYNC: OnceLock<AskAsync> = OnceLock::new();
static HOST_COMPAT: LazyLock<RwLock<Option<HostCompat>>> = LazyLock::new(Default::default);

pub fn answer_with(ask: Ask) {
    let _ = ASK.set(ask);
}

pub fn answer_async_with(ask: AskAsync) {
    let _ = ASK_ASYNC.set(ask);
}

/// Seed the cached host compatibility bundle from the initial server mirror.
pub fn seed_host_compat(compat: HostCompat) {
    *HOST_COMPAT.write() = Some(compat);
}

pub(crate) fn ask<T: DeserializeOwned>(method: &str, params: Value) -> anyhow::Result<T> {
    let send = ASK
        .get()
        .ok_or_else(|| anyhow::anyhow!("no server to ask"))?;
    Ok(serde_json::from_value(send(method, params)?)?)
}

pub(crate) fn ask_async<T: DeserializeOwned>(
    method: &str,
    params: Value,
) -> impl Future<Output = anyhow::Result<T>> + Send + 'static {
    let fut = ASK_ASYNC.get().map(|send| send(method, params.clone()));
    let method = method.to_owned();
    async move {
        let value = match fut {
            Some(fut) => fut.await?,
            None => {
                let send = ASK
                    .get()
                    .ok_or_else(|| anyhow::anyhow!("no server to ask"))?;
                send(&method, params)?
            }
        };
        Ok(serde_json::from_value(value)?)
    }
}

fn fetch_host_compat() -> Option<HostCompat> {
    let compat = ask::<HostCompat>("host_compat", Value::Null).ok()?;
    *HOST_COMPAT.write() = Some(compat.clone());
    Some(compat)
}

fn cached_host_compat() -> Option<HostCompat> {
    if let Some(compat) = HOST_COMPAT.read().clone() {
        return Some(compat);
    }
    fetch_host_compat()
}

pub fn list_system_connections() -> anyhow::Result<ConnectionTable> {
    ask("connections", Value::Null)
}

pub async fn list_system_connections_async() -> anyhow::Result<ConnectionTable> {
    ask_async("connections", Value::Null).await
}

pub fn list_running_processes() -> Vec<RunningProcessInfo> {
    ask("running_processes", Value::Null).unwrap_or_default()
}

pub async fn list_running_processes_async() -> Vec<RunningProcessInfo> {
    ask_async("running_processes", Value::Null)
        .await
        .unwrap_or_default()
}

pub fn list_process_nodes() -> Vec<ProcessNode> {
    ask("process_nodes", Value::Null).unwrap_or_default()
}

pub async fn list_process_nodes_async() -> Vec<ProcessNode> {
    ask_async("process_nodes", Value::Null)
        .await
        .unwrap_or_default()
}

pub fn lookup_process(pid: u32) -> Option<RunningProcessInfo> {
    ask("lookup_process", json!(pid)).unwrap_or_default()
}

pub fn try_list_system_interfaces() -> anyhow::Result<Vec<NetworkInterfaceInfo>> {
    ask("interfaces", Value::Null)
}

pub async fn try_list_system_interfaces_async() -> anyhow::Result<Vec<NetworkInterfaceInfo>> {
    ask_async("interfaces", Value::Null).await
}

pub fn list_system_interfaces() -> Vec<NetworkInterfaceInfo> {
    try_list_system_interfaces().unwrap_or_default()
}

/// The server's computer. Refreshes the cached readiness and dependency bundle
/// in the same round-trip so render paths never hit the server again.
pub fn probe_host(_: Option<&Path>) -> HostEnvironment {
    fetch_host_compat()
        .map(|compat| compat.env)
        .unwrap_or_else(HostEnvironment::unknown)
}

/// Reads from the cached host compatibility bundle; respects simulated
/// elevation (`env.is_elevated == true` when the host is unprivileged).
pub fn assess_engine(mode: EngineMode, env: &HostEnvironment) -> EngineReadiness {
    if let Some(compat) = cached_host_compat() {
        let list = if env.is_elevated && !compat.env.is_elevated {
            &compat.elevated_readiness
        } else {
            &compat.readiness
        };
        if let Some(found) = list.iter().find(|entry| entry.mode == mode) {
            return found.clone();
        }
    }
    EngineReadiness::unknown()
}

pub fn start_install(script: &str, elevated: bool) -> bool {
    ask("start_install", json!([script, elevated])).unwrap_or_default()
}

/// A lost connection ends the wait instead of polling for ever.
pub fn install_progress() -> InstallProgress {
    ask("install_progress", Value::Null).unwrap_or_else(|err| InstallProgress {
        output: err.to_string(),
        result: Some(Err(InstallError::Failed(None))),
    })
}

pub fn install_script(missing: &[Dependency], manager: Option<PackageManager>) -> Option<String> {
    ask("install_script", json!([missing, manager])).unwrap_or_default()
}

pub fn missing_dependencies(_: &HostEnvironment) -> Vec<Dependency> {
    cached_host_compat()
        .map(|compat| compat.missing_deps)
        .unwrap_or_default()
}

pub fn terminal_command(script: &str, elevated: bool) -> String {
    ask("terminal_command", json!([script, elevated])).unwrap_or_else(|_| script.to_owned())
}

pub fn can_run_as_root(elevated: bool) -> bool {
    ask("can_run_as_root", json!(elevated)).unwrap_or(elevated)
}

/// The routing engines as the server's build knows them.
pub struct EngineRegistry;

impl EngineRegistry {
    pub fn with_defaults() -> Self {
        Self
    }

    pub fn descriptors(&self) -> Vec<EngineDescriptor> {
        ask("engines", Value::Null).unwrap_or_default()
    }
}

/// The running resolver's counters, mirrored from each poll for the protection page.
pub mod dns {
    use parking_lot::RwLock;
    use serde::{Deserialize, Serialize};
    use std::sync::{Arc, LazyLock};

    #[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
    pub struct PoolStats {
        pub mappings: usize,
        pub capacity: usize,
    }

    #[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
    pub struct DnsStats {
        pub queries: u64,
        pub fake_answers: u64,
        pub forwarded: u64,
        pub upstream_errors: u64,
        pub fail_closed: u64,
        pub pool: PoolStats,
    }

    pub struct DnsService(DnsStats);

    impl DnsService {
        pub fn stats(&self) -> DnsStats {
            self.0
        }
    }

    static MIRRORED: LazyLock<RwLock<Option<DnsStats>>> = LazyLock::new(Default::default);

    /// Store the latest resolver counters received from the server mirror.
    pub fn mirror(stats: Option<DnsStats>) {
        *MIRRORED.write() = stats;
    }

    pub fn current() -> Option<Arc<DnsService>> {
        (*MIRRORED.read()).map(|stats| Arc::new(DnsService(stats)))
    }
}

/// Loop protection counters, mirrored for the protection page.
pub mod loop_guard {
    use parking_lot::Mutex;

    #[derive(Debug, Default, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
    pub struct LoopDiagnostics {
        pub self_loops: u64,
        pub connection_bursts: u64,
        pub dns_loops: u64,
        pub dns_type_blocks: u64,
        pub malformed_dns: u64,
        pub flow_limit_hits: u64,
    }

    #[derive(Default)]
    pub struct LoopGuard(Mutex<LoopDiagnostics>);

    impl LoopGuard {
        pub fn diagnostics(&self) -> LoopDiagnostics {
            *self.0.lock()
        }

        pub fn mirror(&self, seen: LoopDiagnostics) {
            *self.0.lock() = seen;
        }
    }
}
