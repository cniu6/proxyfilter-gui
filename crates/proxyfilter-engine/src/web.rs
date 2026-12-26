//! The queries of this crate as the web console's page asks them: the server
//! that sent the page runs them on its computer and answers.

use crate::connections::ConnectionTable;
use crate::os_compat::{
    Dependency, EngineReadiness, HostEnvironment, InstallError, PackageManager,
};
use crate::process::{ProcessNode, RunningProcessInfo};
use crate::EngineDescriptor;
use proxyfilter_core::{EngineMode, NetworkInterfaceInfo};
use serde::de::DeserializeOwned;
use serde::Deserialize;
use serde_json::{json, Value};
use std::path::Path;
use std::sync::OnceLock;

/// Sends one query and returns the server's answer.
pub type Ask = fn(&str, Value) -> anyhow::Result<Value>;

static ASK: OnceLock<Ask> = OnceLock::new();

pub fn answer_with(ask: Ask) {
    let _ = ASK.set(ask);
}

pub(crate) fn ask<T: DeserializeOwned>(method: &str, params: Value) -> anyhow::Result<T> {
    let send = ASK
        .get()
        .ok_or_else(|| anyhow::anyhow!("no server to ask"))?;
    Ok(serde_json::from_value(send(method, params)?)?)
}

pub fn list_system_connections() -> anyhow::Result<ConnectionTable> {
    ask("connections", Value::Null)
}

pub fn list_running_processes() -> Vec<RunningProcessInfo> {
    ask("running_processes", Value::Null).unwrap_or_default()
}

pub fn list_process_nodes() -> Vec<ProcessNode> {
    ask("process_nodes", Value::Null).unwrap_or_default()
}

pub fn lookup_process(pid: u32) -> Option<RunningProcessInfo> {
    ask("lookup_process", json!(pid)).unwrap_or_default()
}

pub fn try_list_system_interfaces() -> anyhow::Result<Vec<NetworkInterfaceInfo>> {
    ask("interfaces", Value::Null)
}

pub fn list_system_interfaces() -> Vec<NetworkInterfaceInfo> {
    try_list_system_interfaces().unwrap_or_default()
}

/// The server's computer. A lost connection reads as a computer that can
/// run nothing.
pub fn probe_host(_: Option<&Path>) -> HostEnvironment {
    ask("probe_host", Value::Null).unwrap_or_else(|_| HostEnvironment::unknown())
}

pub fn assess_engine(mode: EngineMode, _: &HostEnvironment) -> EngineReadiness {
    ask("assess_engine", json!(mode)).unwrap_or_else(|_| EngineReadiness::unknown())
}

pub fn run_install(script: &str, elevated: bool) -> Result<(), InstallError> {
    ask::<Result<(), InstallError>>("run_install", json!([script, elevated]))
        .unwrap_or(Err(InstallError::Failed(None)))
}

pub fn install_script(missing: &[Dependency], manager: Option<PackageManager>) -> Option<String> {
    ask("install_script", json!([missing, manager])).unwrap_or_default()
}

pub fn missing_dependencies(_: &HostEnvironment) -> Vec<Dependency> {
    ask("missing_dependencies", Value::Null).unwrap_or_default()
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

/// The running resolver's counters, for the protection page.
pub mod dns {
    use serde::{Deserialize, Serialize};
    use std::sync::Arc;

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

    pub fn current() -> Option<Arc<DnsService>> {
        super::ask::<Option<DnsStats>>("dns_stats", serde_json::Value::Null)
            .unwrap_or_default()
            .map(|stats| Arc::new(DnsService(stats)))
    }
}

/// State of the per-application adapter rules.
pub mod independent_nic {
    use serde::{Deserialize, Serialize};

    #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
    pub enum PathState {
        Active,
        Pending,
        Unsupported,
    }

    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    pub struct RuleStatus {
        pub rule_id: String,
        pub state: PathState,
        pub detail: String,
    }

    pub fn published_statuses() -> Vec<RuleStatus> {
        super::ask("independent_statuses", serde_json::Value::Null).unwrap_or_default()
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
