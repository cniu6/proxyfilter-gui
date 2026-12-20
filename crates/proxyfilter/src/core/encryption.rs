//! Serialized encryption lifecycle operations on [`UnifiedCore`].

use super::{CommandState, UnifiedCore};
use anyhow::Result;

impl UnifiedCore {
    /// Whether configuration and saved profiles are currently encrypted at rest.
    pub fn is_encrypted(&self) -> bool {
        self.lifecycle.persistence.session_key().is_set()
    }

    /// Atomically encrypt `config.toml`, its backup, and every saved profile
    /// (plus profile backups) under `passphrase`.
    pub fn enable_encryption(&self, passphrase: &str) -> Result<()> {
        self.sync(CommandState::Applying, |state, _session| {
            state.persistence.enable_encryption(passphrase)
        })
    }

    /// Confirm `current_passphrase`, then atomically decrypt all configuration
    /// files, profiles, and backups back to plaintext.
    pub fn disable_encryption(&self, current_passphrase: &str) -> Result<()> {
        self.sync(CommandState::Applying, |state, _session| {
            state.persistence.disable_encryption(current_passphrase)
        })
    }

    /// Re-encrypt all configuration files, profiles, and backups atomically
    /// under a fresh salt and `new_passphrase`.
    pub fn change_passphrase(&self, current_passphrase: &str, new_passphrase: &str) -> Result<()> {
        self.sync(CommandState::Applying, |state, _session| {
            state
                .persistence
                .change_passphrase(current_passphrase, new_passphrase)
        })
    }
}
