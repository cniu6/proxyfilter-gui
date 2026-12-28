//! Per-app redirect engines: Linux nftables and eBPF, macOS pf and Network
//! Extension, Windows WFP connect redirect, which need no injection into the
//! app, and process injection on Windows and Linux ([`inject`]). The OS or the
//! hook sends each app connection to a loopback listener of ours
//! together with its original destination; [`crate::transparent`] then
//! applies the rules exactly like the TUN stack.
//!
//! Every backend shares this lifecycle: `start` installs the OS redirect only
//! after the listeners are bound, `stop` removes it before closing them, and a
//! failed start leaves nothing behind.

#[cfg(unix)]
pub(crate) mod cmd;
#[cfg(target_os = "linux")]
pub(crate) mod ebpf;
#[cfg(target_os = "linux")]
pub(crate) mod gateway;
pub(crate) mod inject;
/// `proxyfilter run`: a program started with the injection library preloaded.
#[cfg(target_os = "linux")]
pub use inject::preload::{run as run_preloaded, RunRefusal};
#[cfg(any(target_os = "macos", all(test, unix)))]
pub(crate) mod ne;
#[cfg(target_os = "linux")]
pub(crate) mod nft;
#[cfg(any(target_os = "macos", test))]
pub(crate) mod pf;
pub(crate) mod specs;
pub(crate) mod wfp_redirect;

use crate::{EngineCapabilities, EngineContext, EngineStatus, TrafficEngine};
use anyhow::{bail, Result};
use parking_lot::Mutex;
use proxyfilter_core::{EngineMode, ImplementationStage};
use std::sync::Arc;

/// A running redirect: listeners plus the OS rules pointing at them.
pub(crate) trait Active: Send {
    /// Publish a new policy for connections accepted from now on.
    fn replace(&self, ctx: Arc<EngineContext>);
    /// False once the worker died; the OS rules are still in place until `stop`.
    fn healthy(&self) -> bool;
    /// Remove the OS redirect first, then close the listeners.
    fn stop(self: Box<Self>) -> Result<()>;
}

/// The fixed facts about one redirect backend.
pub(crate) struct Spec {
    pub mode: EngineMode,
    pub name: &'static str,
    /// Whether this build carries the data plane for the running OS.
    pub available: bool,
    /// Stage when available: `Real` once verified end to end on that OS.
    pub stage: ImplementationStage,
    pub capabilities: fn() -> EngineCapabilities,
    /// Bind, install and run. Must undo its own partial work on failure.
    pub start: fn(Arc<EngineContext>) -> Result<Box<dyn Active>>,
}

/// A [`TrafficEngine`] around one [`Spec`].
pub struct RedirectEngine {
    spec: &'static Spec,
    active: Mutex<Option<Box<dyn Active>>>,
}

impl RedirectEngine {
    pub(crate) fn new(spec: &'static Spec) -> Self {
        Self {
            spec,
            active: Mutex::new(None),
        }
    }
}

impl Drop for RedirectEngine {
    fn drop(&mut self) {
        if let Some(active) = self.active.get_mut().take() {
            let _ = active.stop();
        }
    }
}

impl TrafficEngine for RedirectEngine {
    fn mode(&self) -> EngineMode {
        self.spec.mode
    }

    fn name(&self) -> &'static str {
        self.spec.name
    }

    fn stage(&self) -> ImplementationStage {
        if self.spec.available {
            self.spec.stage
        } else {
            ImplementationStage::PreRegisteredStub
        }
    }

    fn capabilities(&self) -> EngineCapabilities {
        let mut caps = (self.spec.capabilities)();
        if !self.spec.available {
            caps.tcp = false;
            caps.udp = false;
            caps.process_attribution = false;
        }
        caps
    }

    fn status(&self) -> EngineStatus {
        match self.active.lock().as_ref() {
            Some(active) if active.healthy() => EngineStatus::Running,
            Some(_) => EngineStatus::Degraded,
            None => EngineStatus::Stopped,
        }
    }

    fn start(&self, ctx: Arc<EngineContext>) -> Result<()> {
        let mut slot = self.active.lock();
        if slot.is_some() {
            bail!("{} 已在运行", self.spec.name);
        }
        *slot = Some((self.spec.start)(ctx)?);
        Ok(())
    }

    fn stop(&self) -> Result<()> {
        match self.active.lock().take() {
            Some(active) => active.stop(),
            None => Ok(()),
        }
    }

    fn replace_context(&self, ctx: Arc<EngineContext>) -> Result<()> {
        match self.active.lock().as_ref() {
            Some(active) => {
                active.replace(ctx);
                Ok(())
            }
            None => bail!("{} 未运行，无法替换配置", self.spec.name),
        }
    }
}

#[cfg(test)]
mod tests;
