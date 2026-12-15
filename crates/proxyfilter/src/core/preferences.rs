//! Local preferences do not invalidate routing drafts or follow profile imports.

use super::{notices, CommandState, UnifiedCore};
use crate::{journal::Journal, problem::Problem};
use anyhow::{Context, Result};
use parking_lot::RwLock;
use proxyfilter_core::{PersistenceStore, Preferences};
use std::sync::Arc;

pub(super) struct LocalSettings {
    value: RwLock<Preferences>,
    warning: RwLock<Option<Problem>>,
}

impl LocalSettings {
    pub(super) fn load(store: &PersistenceStore) -> Self {
        let (value, warning) = match store.load_preferences_with_warning() {
            Ok((prefs, warning)) => (prefs, warning.map(|_| notices::PREFS_WARNING)),
            Err(_) => (Preferences::default(), Some(notices::PREFS_WARNING)),
        };
        Self {
            value: RwLock::new(value),
            warning: RwLock::new(warning),
        }
    }

    pub(super) fn value(&self) -> Preferences {
        *self.value.read()
    }

    pub(super) fn warning(&self) -> Option<Problem> {
        *self.warning.read()
    }
}

impl UnifiedCore {
    /// Last successfully saved preferences. This never reads from disk.
    pub fn preferences(&self) -> Preferences {
        self.settings.value()
    }

    /// Run on a background thread. Only the UI activates the new language after success.
    pub fn save_preferences(&self, prefs: Preferences) -> Result<()> {
        self.sync(CommandState::Applying, |state, _| {
            state
                .persistence
                .save_preferences(&prefs)
                .context(notices::PREFS_SAVE)?;
            *self.settings.value.write() = prefs;
            // Preference persistence has committed. Cleanup errors must not revert the UI
            // or pretend the preference write failed.
            let warning = self
                .journal()
                .set_retention(prefs.retention_days)
                .err()
                .map(|_| {
                    self.journal().record(notices::PREFS_CLEANUP.code());
                    notices::PREFS_CLEANUP
                });
            *self.settings.warning.write() = warning;
            Ok(())
        })
    }

    /// Bounded event writer. The journal becomes inert before the directory lock is released.
    pub(crate) fn journal(&self) -> &Arc<Journal> {
        &self.lifecycle.journal
    }

    /// Run confirmed log cleanup under the same shutdown barrier as preference saves.
    pub fn clear_logs(&self) -> Result<()> {
        self.sync(CommandState::Applying, |_, _| {
            self.journal().clear().context(notices::LOGS_CLEAR)?;
            let mut warning = self.settings.warning.write();
            if warning.is_some_and(|p| p.code() == notices::PREFS_CLEANUP.code()) {
                *warning = None;
            }
            Ok(())
        })
    }
}
