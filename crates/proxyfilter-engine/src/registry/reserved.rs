//! Shared fail-closed implementation for reserved modes and failed registrations.
use crate::{EngineCapabilities, EngineContext, EngineStatus, TrafficEngine};
use anyhow::Result;
use parking_lot::RwLock;
use proxyfilter_core::{EngineMode, ImplementationStage};
use std::sync::Arc;

pub(crate) struct Slot {
    mode: EngineMode,
    name: &'static str,
    reason: String,
    status: RwLock<EngineStatus>,
}

impl Slot {
    pub(crate) fn new(mode: EngineMode, name: &'static str, reason: impl Into<String>) -> Self {
        Self {
            mode,
            name,
            reason: reason.into(),
            status: RwLock::new(EngineStatus::Stopped),
        }
    }

    fn unsupported(&self) -> anyhow::Error {
        std::io::Error::new(std::io::ErrorKind::Unsupported, self.reason.clone()).into()
    }
}

/// Only reserved engines implement this internal trait. A slot deliberately
/// stores no runtime context, worker or active policy.
pub(crate) trait Reserved: Send + Sync {
    fn slot(&self) -> &Slot;
}

impl Reserved for Slot {
    fn slot(&self) -> &Slot {
        self
    }
}

impl<T: Reserved> TrafficEngine for T {
    fn mode(&self) -> EngineMode {
        self.slot().mode
    }
    fn name(&self) -> &'static str {
        self.slot().name
    }
    fn stage(&self) -> ImplementationStage {
        ImplementationStage::PreRegisteredStub
    }
    fn capabilities(&self) -> EngineCapabilities {
        EngineCapabilities {
            tcp: false,
            udp: false,
            process_attribution: false,
            anti_cheat_safe: false,
            zero_drop_on_exit: false,
            requires_admin: false,
            requires_driver: false,
            notes: self.slot().reason.clone(),
        }
    }
    fn status(&self) -> EngineStatus {
        *self.slot().status.read()
    }
    fn prepare(&self, _ctx: Arc<EngineContext>) -> Result<()> {
        Err(self.slot().unsupported())
    }
    fn start(&self, _ctx: Arc<EngineContext>) -> Result<()> {
        *self.slot().status.write() = EngineStatus::StubReady;
        Err(self.slot().unsupported())
    }
    fn stop(&self) -> Result<()> {
        *self.slot().status.write() = EngineStatus::Stopped;
        Ok(())
    }
}
