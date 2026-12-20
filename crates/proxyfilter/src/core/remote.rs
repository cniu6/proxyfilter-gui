//! Operations a remote controller (the IPC server) needs from the owner.

use super::{notices, UnifiedCore};
use anyhow::{ensure, Result};
use proxyfilter_core::PersistenceStore;

impl UnifiedCore {
    /// Re-read `config.toml` and apply it as one commit. A file that only
    /// loads through the backup copy is refused, so a remote reload can never
    /// silently roll the profile back.
    pub(crate) fn reload_config(&self) -> Result<()> {
        let (cfg, warning) =
            PersistenceStore::new(&self.data_dir)
                .load_config_with_warning()
                .map_err(|e| notices::classify(e, notices::CONFIG_READ))?;
        ensure!(warning.is_none(), notices::CONFIG_INVALID);
        self.apply_config(cfg).map(|_| ())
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
        self.exit.notify_one();
    }
}
