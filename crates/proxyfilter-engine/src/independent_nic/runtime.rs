//! Lifecycle of the independent path inside `DirectNicEngine`: builds the
//! per-OS policy, applies it, polls for newly started processes and always
//! reverts on stop or drop.

use super::*;
use anyhow::Result;
use proxyfilter_core::RoutingRule;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Duration;

type SharedPolicy = Arc<Mutex<Box<dyn IndependentNicPolicy + Send>>>;

fn new_policy() -> Option<Box<dyn IndependentNicPolicy + Send>> {
    match TargetOs::current()? {
        #[cfg(target_os = "linux")]
        TargetOs::Linux => Some(Box::new(linux::LinuxIndependentNic::new(
            SystemHost,
            std::process::id(),
        ))),
        #[cfg(target_os = "macos")]
        TargetOs::MacOs => Some(Box::new(macos::MacOsIndependentNic::new(SystemHost))),
        TargetOs::Windows => Some(Box::new(windows::WindowsIndependentNic::default())),
        _ => None,
    }
}

fn snapshot_processes() -> Vec<ProcLite> {
    crate::process::list_running_processes()
        .into_iter()
        .map(|p| ProcLite {
            pid: p.pid,
            name: p.name,
            path: p.path,
        })
        .collect()
}

pub struct Controller {
    policy: SharedPolicy,
    stop: Arc<AtomicBool>,
    poller: Option<std::thread::JoinHandle<()>>,
}

impl Controller {
    /// `Ok(None)` when this OS has no policy backend at all.
    pub fn start(rules: &[RoutingRule], adapters: &[NetworkInterfaceInfo]) -> Result<Option<Self>> {
        let Some(policy) = new_policy() else {
            return Ok(None);
        };
        let policy: SharedPolicy = Arc::new(Mutex::new(policy));
        let controller = Self {
            policy: Arc::clone(&policy),
            stop: Arc::new(AtomicBool::new(false)),
            poller: None,
        };
        controller.reload(rules, adapters)?;
        let mut controller = controller;
        if TargetOs::current() == Some(TargetOs::Linux) {
            let stop = Arc::clone(&controller.stop);
            controller.poller = std::thread::Builder::new()
                .name("pf-independent-nic".into())
                .spawn(move || {
                    while !stop.load(Ordering::SeqCst) {
                        for _ in 0..20 {
                            if stop.load(Ordering::SeqCst) {
                                return;
                            }
                            std::thread::sleep(Duration::from_millis(100));
                        }
                        let procs = snapshot_processes();
                        let mut p = policy.lock();
                        let prev = p.status();
                        let joined = p.refresh(&procs);
                        let next = p.status();
                        if joined > 0 || prev != next {
                            publish_statuses(next);
                        }
                    }
                })
                .ok();
        }
        Ok(Some(controller))
    }

    /// Re-plan and apply. On failure the previous state is already reverted
    /// and the (pending) statuses are published.
    pub fn reload(&self, rules: &[RoutingRule], adapters: &[NetworkInterfaceInfo]) -> Result<()> {
        let mut p = self.policy.lock();
        let plan = p.plan(rules, adapters);
        let result = p.apply(&plan, &snapshot_processes());
        publish_statuses(p.status());
        result
    }

    pub fn is_active(&self) -> bool {
        self.policy
            .lock()
            .status()
            .iter()
            .any(|s| s.state == PathState::Active || s.state == PathState::Pending)
    }

    pub fn has_unsupported(&self) -> bool {
        self.policy
            .lock()
            .status()
            .iter()
            .any(|s| s.state == PathState::Unsupported)
    }

    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(handle) = self.poller.take() {
            let _ = handle.join();
        }
        for problem in self.policy.lock().revert() {
            tracing::warn!(%problem, "independent NIC cleanup");
        }
        publish_statuses(Vec::new());
    }
}

impl Drop for Controller {
    fn drop(&mut self) {
        self.stop();
    }
}
