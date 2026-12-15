//! Admission is independent of the session lock, disk access and listener shutdown.

use super::{notices, Lifecycle, UnifiedCore};
use anyhow::{anyhow, ensure, Context, Result};
use arc_swap::ArcSwap;
use parking_lot::{Condvar, Mutex};
use proxyfilter_core::{AppConfig, EngineMode};
use std::future::Future;
use std::sync::atomic::Ordering;
use std::sync::Arc;

/// A whole profile or an explicit lifecycle action. PAC selection requires user consent.
pub enum AppCommand {
    Apply(Box<AppConfig>),
    Switch(EngineMode),
    Start,
    Stop,
}

/// Nonblocking UI status, including accepted work still waiting for a blocking thread.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommandState {
    Idle,
    Applying,
    Switching,
    Starting,
    Stopping,
    Closing,
}

impl AppCommand {
    fn state(&self) -> CommandState {
        match self {
            Self::Apply(_) => CommandState::Applying,
            Self::Switch(_) => CommandState::Switching,
            Self::Start => CommandState::Starting,
            Self::Stop => CommandState::Stopping,
        }
    }

    fn execute(self, lifecycle: &Lifecycle, expected: u64) -> Result<u64> {
        lifecycle.run(|state, session| {
            // Check inside the same critical section as the operation, before any side effect.
            ensure!(
                state.revision.load(Ordering::Acquire) == expected,
                notices::STALE
            );
            match self {
                Self::Apply(cfg) => {
                    state.commit(session, *cfg)?;
                }
                Self::Switch(mode) => state.switch(session, mode)?,
                Self::Start => state.start_engine(session)?,
                Self::Stop => state.stop_engine(session)?,
            }
            Ok(state.revision.load(Ordering::Acquire))
        })
    }
}

pub(super) struct Commands {
    state: ArcSwap<CommandState>,
    // Kept separate because Closing may still have an accepted command to drain.
    active: Mutex<bool>,
    drained: Condvar,
}

impl Default for Commands {
    fn default() -> Self {
        Self {
            state: ArcSwap::from_pointee(CommandState::Idle),
            active: Mutex::new(false),
            drained: Condvar::new(),
        }
    }
}

impl Commands {
    pub(super) fn begin(self: &Arc<Self>, state: CommandState) -> Result<Permit> {
        let mut active = self.active.try_lock().context(notices::BUSY)?;
        ensure!(
            **self.state.load() != CommandState::Closing,
            notices::CLOSING
        );
        ensure!(!*active, notices::BUSY);
        *active = true;
        self.state.store(Arc::new(state));
        Ok(Permit(Arc::clone(self)))
    }

    pub(super) fn close(&self) {
        let mut active = self.active.lock();
        self.state.store(Arc::new(CommandState::Closing));
        #[cfg(test)]
        self.drained.notify_all();
        while *active {
            self.drained.wait(&mut active);
        }
    }

    #[cfg(test)]
    pub(super) fn wait_for_state(&self, state: CommandState, timeout: std::time::Duration) {
        let deadline = std::time::Instant::now() + timeout;
        let mut active = self.active.lock();
        while **self.state.load() != state {
            assert!(!self.drained.wait_until(&mut active, deadline).timed_out());
        }
    }
}

/// Lives in the worker, never in its optional consumer. Unwinding also releases the slot.
pub(super) struct Permit(Arc<Commands>);

impl Drop for Permit {
    fn drop(&mut self) {
        let mut active = self.0.active.lock();
        *active = false;
        if **self.0.state.load() != CommandState::Closing {
            self.0.state.store(Arc::new(CommandState::Idle));
        }
        self.0.drained.notify_all();
    }
}

impl UnifiedCore {
    /// Read this before rendering. During transitions show progress without waiting on
    /// configuration, listener or probe locks. Closing never returns to Idle.
    pub fn command_state(&self) -> CommandState {
        **self.commands.state.load()
    }

    /// Accept at most one operation. Use the revision captured when the draft was created.
    /// Busy and closing are immediate errors. Await for the committed profile revision
    /// or transaction error. Dropping the future leaves the accepted operation running.
    /// Native lookups can delay the shared blocking pool, so completion has no deadline.
    pub fn try_submit(
        &self,
        command: AppCommand,
        expected_config_revision: u64,
    ) -> Result<impl Future<Output = Result<u64>> + Send + 'static> {
        let permit = self
            .commands
            .begin(command.state())
            .inspect_err(|e| notices::record(self.journal(), e))?;
        let lifecycle = Arc::clone(&self.lifecycle);
        let journal = Arc::downgrade(self.journal());
        let task = self.runtime().spawn_blocking(move || {
            let _permit = permit;
            command.execute(&lifecycle, expected_config_revision)
        });
        Ok(async move {
            task.await.map_err(|_| {
                if let Some(writer) = journal.upgrade() {
                    writer.record(notices::TASK_STOPPED.code());
                }
                anyhow!(notices::TASK_STOPPED)
            })?
        })
    }
}
