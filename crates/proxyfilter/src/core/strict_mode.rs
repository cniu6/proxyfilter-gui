//! Keep strict mode's permit in step with what is actually serving traffic.
//! The block itself is installed in Windows (see `proxyfilter_engine::strict`)
//! and needs nothing from this process to hold.

use super::{notices, CommandState, Lifecycle, UnifiedCore};
use anyhow::{ensure, Context, Result};
use parking_lot::Mutex;
use proxyfilter_core::EngineMode;
use proxyfilter_engine::strict::{self, Allowance, Scope};
use proxyfilter_engine::EngineStatus;
use std::ffi::OsString;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

const SCRIPT: &str = "strict-recovery.ps1";

enum Permit {
    Real(#[allow(dead_code)] Allowance),
    #[cfg(test)]
    Mock,
}

#[derive(Default)]
pub(super) struct StrictGate {
    on: AtomicBool,
    #[cfg(test)]
    mock: AtomicBool,
    open: Mutex<Option<(Scope, Permit)>>,
}

impl StrictGate {
    /// Block again until the next `sync_strict`. Called before anything that
    /// routes traffic is stopped, so nothing slips out unrouted meanwhile.
    pub(super) fn close(&self) {
        *self.open.lock() = None;
    }
}

/// What the settings page shows.
#[derive(Debug, Clone, Copy)]
#[cfg_attr(not(feature = "desktop"), allow(dead_code))]
pub(crate) struct StrictStatus {
    pub supported: bool,
    pub on: bool,
    /// Traffic is currently let through because we are routing it.
    pub routing: bool,
}

impl Lifecycle {
    /// What the running engines justify letting through.
    fn strict_scope(&self) -> Option<Scope> {
        let cfg = self.config.read();
        if self.active_engine.read().status() == EngineStatus::Running {
            return Some(match cfg.active_engine {
                EngineMode::Tun => Scope::Adapter {
                    name: cfg.tun_name.clone(),
                    ipv6: cfg.tun_ipv6,
                },
                EngineMode::MixedInbound => Scope::Resolver,
                _ => Scope::Everything,
            });
        }
        self.ports.any_running().then_some(Scope::Resolver)
    }

    /// Open the permit that fits the current state, or close it.
    pub(super) fn sync_strict(&self) {
        if !self.strict.on.load(Ordering::Acquire) {
            self.strict.close();
            return;
        }
        let next = self.strict_scope().and_then(|scope| {
            #[cfg(test)]
            if self.strict.mock.load(Ordering::Acquire) {
                return Some((scope, Permit::Mock));
            }
            match strict::allow(&scope) {
                Ok(open) => Some((scope, Permit::Real(open))),
                Err(error) => {
                    notices::record(&self.journal, &error.context(notices::STRICT_FAILED));
                    None
                }
            }
        });
        // The new permit exists before the old one is dropped.
        *self.strict.open.lock() = next;
    }

    /// Close the permit if what it was opened for is gone, such as an engine
    /// that stopped on its own.
    fn drop_stale_permit(&self) {
        if self.strict.open.lock().is_none() {
            return;
        }
        let scope = self.strict_scope();
        let mut open = self.strict.open.lock();
        if open.as_ref().map(|(s, _)| s) != scope.as_ref() {
            *open = None;
        }
    }
}

impl UnifiedCore {
    /// Read strict mode at startup: renew the filters for this executable's
    /// path, and report whether routing has to start to restore the network.
    pub(super) fn strict_boot(&self) -> bool {
        if !strict::is_on() {
            return false;
        }
        self.lifecycle.strict.on.store(true, Ordering::Release);
        if !proxyfilter_engine::is_process_elevated() {
            self.recovery.lock().push(notices::STRICT_NEEDS_ADMIN);
            return false;
        }
        let renewed = std::env::current_exe()
            .map_err(anyhow::Error::from)
            .and_then(|exe| strict::enable(&exe, &[]));
        if let Err(error) = renewed {
            notices::record(self.journal(), &error.context(notices::STRICT_FAILED));
            self.recovery.lock().push(notices::STRICT_FAILED);
        }
        true
    }

    /// Watch for engines that die while traffic is being let through.
    pub(super) fn watch_strict(&self) {
        if !self.lifecycle.strict.on.load(Ordering::Acquire) {
            return;
        }
        let state = Arc::downgrade(&self.lifecycle);
        self.runtime().spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_secs(1));
            loop {
                tick.tick().await;
                let Some(state) = state.upgrade() else { break };
                if !state.strict.on.load(Ordering::Acquire) {
                    break;
                }
                state.drop_stale_permit();
            }
        });
    }

    #[cfg_attr(not(feature = "desktop"), allow(dead_code))]
    pub(crate) fn strict_status(&self) -> StrictStatus {
        StrictStatus {
            supported: strict::supported(),
            on: self.lifecycle.strict.on.load(Ordering::Acquire),
            routing: self.lifecycle.strict.open.lock().is_some(),
        }
    }

    #[cfg(test)]
    pub(super) fn enable_strict_for_test(&self) {
        self.lifecycle.strict.mock.store(true, Ordering::Release);
        self.lifecycle.strict.on.store(true, Ordering::Release);
        self.lifecycle.sync_strict();
    }

    /// Turn strict mode on or off. Both need administrator rights.
    #[cfg_attr(not(feature = "desktop"), allow(dead_code))]
    pub(crate) fn set_strict(&self, on: bool) -> Result<()> {
        self.sync(CommandState::Applying, |state, _| {
            ensure!(
                proxyfilter_engine::is_process_elevated(),
                notices::STRICT_NEEDS_ADMIN
            );
            if on {
                // The way out has to exist before the block does.
                write_recovery(&self.data_dir).context(notices::STRICT_FAILED)?;
                let exe = std::env::current_exe().context(notices::STRICT_FAILED)?;
                strict::enable(&exe, &[]).context(notices::STRICT_FAILED)?;
                state.strict.on.store(true, Ordering::Release);
                state.sync_strict();
            } else {
                state.strict.close();
                strict::disable().context(notices::STRICT_FAILED)?;
                state.strict.on.store(false, Ordering::Release);
            }
            Ok(())
        })?;
        if on {
            self.watch_strict();
        }
        Ok(())
    }
}

fn write_recovery(data_dir: &Path) -> std::io::Result<()> {
    std::fs::write(data_dir.join(SCRIPT), strict::recovery_script())?;
    std::fs::write(
        data_dir.join("strict-recovery.cmd"),
        format!(
            "@powershell -NoProfile -ExecutionPolicy Bypass -File \"%~dp0{SCRIPT}\"\r\n@pause\r\n"
        ),
    )
}

/// `--strict-off` and `--strict-status`: the way out from a terminal, without
/// opening the app or its data.
pub(crate) fn run_command(args: &[OsString]) -> Option<Result<()>> {
    let [only] = args else { return None };
    let off = match only.to_str()? {
        "--strict-off" => true,
        "--strict-status" => false,
        _ => return None,
    };
    #[cfg(windows)]
    let _ = proxyfilter_engine::platform::attach_parent_console();
    Some((|| {
        if off {
            ensure!(
                proxyfilter_engine::is_process_elevated(),
                notices::STRICT_NEEDS_ADMIN
            );
            strict::disable().context(notices::STRICT_FAILED)?;
        }
        println!(
            "strict mode: {}",
            if strict::is_on() { "on" } else { "off" }
        );
        Ok(())
    })())
}
