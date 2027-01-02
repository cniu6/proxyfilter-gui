//! Operations a remote controller (the IPC server) needs from the owner.

use super::{notices, CommandState, UnifiedCore};
use anyhow::{ensure, Result};

impl UnifiedCore {
    /// Re-read `config.toml` and apply it as one commit inside the session lock
    /// so encrypted stores reuse the active session key and concurrent saves never race.
    pub(crate) fn reload_config(&self) -> Result<()> {
        self.sync(CommandState::Applying, |state, session| {
            let (cfg, warning) = state
                .persistence
                .load_config_with_warning()
                .map_err(|e| notices::classify(e, notices::CONFIG_READ))?;
            ensure!(warning.is_none(), notices::CONFIG_INVALID);
            state.commit(session, cfg).map(|_| ())
        })
    }

    /// Stable code of the last listener failure, if any.
    pub(crate) fn last_error_code(&self) -> Option<&'static str> {
        self.lifecycle
            .engine_error
            .read()
            .as_ref()
            .map(|problem| problem.code())
    }

    /// Wakes `wait_for_exit`, as Ctrl+C would.
    pub(crate) fn request_exit(&self) {
        self.exit_flag
            .store(true, std::sync::atomic::Ordering::Release);
        self.exit.notify_one();
    }
}
