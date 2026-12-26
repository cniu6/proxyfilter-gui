//! Saved routing snapshots ("profiles") layered on the committed configuration.
//!
//! Reads (`list_profiles`, `active_profile`, `export_profile`) never take the
//! session lock, so they are safe on a UI timer tick. Mutations run inside
//! `sync` like every other command. Every successful `commit` write-throughs
//! the active profile's file; a write failure is reported via `diagnostic`
//! without failing the commit that already happened.

use super::notices;
use super::{CommandState, Lifecycle, Session, UnifiedCore};
use anyhow::{anyhow, ensure, Context, Result};
use proxyfilter_core::{
    decode_profile_toml, encode_profile_toml, export_profile_string, import_profile_from_str,
    AppConfig, ExportFormat, ProfileInfo, ProfileLibrary, RoutingProfile, RuleAction,
};

/// Outcome of `switch_profile`: which pre-switch snapshot, if any, was
/// archived automatically so the UI can mention it.
#[derive(Debug)]
pub struct SwitchReport {
    /// Display name of the auto-created "切换前备份 …" profile, present only
    /// when the previous routing had never been archived to a profile.
    pub backup_name: Option<String>,
}

impl UnifiedCore {
    fn profiles_ready(&self) -> Result<()> {
        ensure!(
            self.command_state() != CommandState::Closing,
            notices::CLOSING
        );
        Ok(())
    }

    /// List saved snapshots. Pure directory IO; never takes the session lock.
    pub fn list_profiles(&self) -> Result<Vec<ProfileInfo>> {
        self.profiles_ready()?;
        self.lifecycle.profiles.list()
    }

    /// ID of the profile the committed configuration belongs to, if any.
    pub fn active_profile(&self) -> Option<String> {
        if self.command_state() == CommandState::Closing {
            return None;
        }
        self.config.read().active_profile.clone()
    }

    /// Save the current routing as a new profile and make it active. The whole
    /// operation is one commit: the config file and the new profile file land
    /// together, and a failure anywhere leaves the old state untouched —
    /// including removing the just-created profile file on a commit failure.
    pub fn save_profile_as(&self, name: &str) -> Result<String> {
        self.sync(CommandState::Applying, |state, session| {
            let cur = state.config.read().clone();
            let profile = cur.routing_profile(name);
            let id = state.profiles.create(name, &profile)?;
            let mut next = cur;
            next.active_profile = Some(id.clone());
            if let Err(error) = state.commit(session, next) {
                // Nothing references the new ID when the commit failed, so the
                // file would be an orphan. Best-effort cleanup; a cleanup
                // failure is reported alongside the original error.
                return match state.profiles.delete(&id) {
                    Ok(()) => Err(error),
                    Err(_) => Err(error.context(notices::PROFILE_CLEANUP)),
                };
            }
            Ok(id)
        })
    }

    /// Replace the routing subset with a saved snapshot inside one commit.
    /// Local settings (listener, engine, protection, ...) are preserved.
    pub fn switch_profile(&self, id: &str) -> Result<SwitchReport> {
        self.sync(CommandState::Applying, |state, session| {
            state.switch_profile(session, id)
        })
    }

    /// Duplicate a saved snapshot without switching. The active profile copies
    /// the running routing, not a possibly stale disk file.
    pub fn duplicate_profile(&self, id: &str, name: &str) -> Result<String> {
        self.sync(CommandState::Applying, |state, _session| {
            let cur = state.config.read().clone();
            let profile = if cur.active_profile.as_deref() == Some(id) {
                cur.routing_profile(name)
            } else {
                state.profiles.load(id)?
            };
            state.profiles.create(name, &profile)
        })
    }

    /// Rename a snapshot's display name. Pure library IO, no commit needed.
    pub fn rename_profile(&self, id: &str, name: &str) -> Result<()> {
        self.profiles_ready()?;
        self.lifecycle.profiles.rename(id, name)
    }

    /// Delete a snapshot. The active profile must be switched away first.
    pub fn delete_profile(&self, id: &str) -> Result<()> {
        self.sync(CommandState::Applying, |state, _session| {
            ensure!(
                state.config.read().active_profile.as_deref() != Some(id),
                notices::PROFILE_ACTIVE
            );
            state.profiles.delete(id)
        })
    }

    /// Store an already-decoded routing snapshot under `name` without making
    /// it active. Used by profile import; returns the new profile ID.
    pub fn import_profile(&self, name: &str, profile: RoutingProfile) -> Result<String> {
        // Run under the session lock so shutdown cannot clear the encryption
        // session key mid-create and leave a plaintext profile in an encrypted dir.
        self.sync(CommandState::Applying, |state, _| {
            state.profiles.create(name, &profile)
        })
    }

    /// Serialize one snapshot. The active profile exports the live routing,
    /// not whatever happens to be on disk at this instant.
    pub fn export_profile(&self, id: &str, format: ExportFormat) -> Result<String> {
        self.profiles_ready()?;
        let active = self.config.read().active_profile.clone();
        let profile = if active.as_deref() == Some(id) {
            // Prefer the stored display name; fall back to the ID when the file
            // is unreadable (the live routing is still the source of truth).
            let name = self
                .lifecycle
                .profiles
                .load(id)
                .map(|stored| stored.name)
                .unwrap_or_else(|_| id.to_string());
            self.config.read().routing_profile(&name)
        } else {
            self.lifecycle.profiles.load(id)?
        };
        export_profile_string(&profile, format)
    }

    /// Read canonical extensible TOML for a saved profile or (when `None`) the live routing subset.
    pub fn read_profile_toml(&self, id: Option<&str>) -> Result<String> {
        self.profiles_ready()?;
        let cur = self.config.read().clone();
        match id {
            None => encode_profile_toml(&cur.routing_profile("Live Routing")),
            Some(target) if cur.active_profile.as_deref() == Some(target) => {
                let name = self
                    .lifecycle
                    .profiles
                    .load(target)
                    .map(|p| p.name)
                    .unwrap_or_else(|_| target.to_owned());
                encode_profile_toml(&cur.routing_profile(&name))
            }
            Some(target) => self.lifecycle.profiles.read_raw_toml(target),
        }
    }

    /// Parse canonical TOML (accepting either native `RoutingProfile` or full `AppConfig` routing
    /// subset) and persist it into `id`, syncing live runtime if `id` is currently active.
    pub fn save_profile_toml(&self, id: &str, raw: &str) -> Result<RoutingProfile> {
        self.sync(CommandState::Applying, |state, session| {
            let parsed = parse_canonical_or_config_toml(raw, None)?;
            let canonical = encode_profile_toml(&parsed)?;
            let cur = state.config.read().clone();
            if cur.active_profile.as_deref() == Some(id) {
                let mut candidate = cur.with_routing(&parsed);
                candidate.active_profile = Some(id.to_owned());
                // Validate merged config (e.g. proxy_ports references) before touching disk.
                candidate.validate()?;
                let prev_bytes = state.profiles.read_raw_bytes(id)?;
                let saved = state.profiles.save_raw_toml(id, &canonical)?;
                if let Err(err) = state.commit(session, candidate) {
                    if let Err(rollback_err) =
                        state.profiles.restore_raw_bytes(id, prev_bytes.as_deref())
                    {
                        notices::record(&state.journal, &rollback_err);
                        return Err(err.context(notices::PROFILE_CLEANUP));
                    }
                    return Err(err);
                }
                Ok(saved)
            } else {
                state.profiles.save_raw_toml(id, &canonical)
            }
        })
    }

    /// Apply raw canonical TOML directly onto the active live routing subset (leaving local
    /// settings intact and backing up/syncing if bound to an active profile).
    pub fn apply_profile_toml(&self, raw: &str) -> Result<RoutingProfile> {
        self.sync(CommandState::Applying, |state, session| {
            let cur = state.config.read().clone();
            let parsed = parse_canonical_or_config_toml(raw, None)?;
            let mut next = cur.with_routing(&parsed);
            next.active_profile = cur.active_profile.clone();
            state.commit(session, next)?;
            Ok(parsed)
        })
    }

    /// Create a brand-new saved profile from canonical TOML text (or exported TOML config).
    pub fn create_profile_from_toml(
        &self,
        raw: &str,
        name_hint: &str,
    ) -> Result<(String, RoutingProfile)> {
        self.sync(CommandState::Applying, |state, _| {
            let parsed = parse_canonical_or_config_toml(
                raw,
                (!name_hint.trim().is_empty()).then_some(name_hint),
            )?;
            let canonical = encode_profile_toml(&parsed)?;
            state.profiles.create_from_toml(&canonical)
        })
    }

    /// Switch the selected member of a `Manual` (or fallback-sticky) proxy group live.
    pub fn select_group_member(&self, group_id: &str, member_id: &str) -> Result<()> {
        self.sync(CommandState::Applying, |state, session| {
            let mut cfg = state.config.read().clone();
            let group = cfg
                .proxy_groups
                .iter_mut()
                .find(|g| g.id == group_id)
                .ok_or_else(|| anyhow!(notices::CONFIG_INVALID))?;
            ensure!(
                group.members.iter().any(|m| m == member_id),
                notices::CONFIG_INVALID
            );
            group.selected_member = Some(member_id.to_owned());
            state.commit(session, cfg)?;
            Ok(())
        })
    }
}

fn parse_canonical_or_config_toml(
    raw: &str,
    fallback_name: Option<&str>,
) -> Result<RoutingProfile> {
    if let Ok(mut profile) = decode_profile_toml(raw) {
        if let Some(name) = fallback_name {
            profile.name = name.trim().to_owned();
        }
        profile.validate()?;
        return Ok(profile);
    }
    let name = fallback_name.unwrap_or("Imported Profile");
    let imported = import_profile_from_str(raw, ExportFormat::Toml, name)?;
    Ok(imported.profile)
}

pub(super) fn has_unarchived_routing(cur: &AppConfig) -> bool {
    !cur.proxies.is_empty()
        || !cur.proxy_groups.is_empty()
        || !cur.proxy_chains.is_empty()
        || !cur.rules.is_empty()
        || cur.default_action != RuleAction::Direct
        || !cur.default_rule_enabled
        || cur.default_rule_priority.is_some()
}

impl Lifecycle {
    /// Before something replaces the live routing wholesale, keep what would
    /// otherwise be lost: the active profile's file, or a dated backup.
    #[cfg(any(feature = "desktop", test))]
    pub(super) fn replace_routing_backup(&self, next: &AppConfig) -> Result<()> {
        let cur = self.config.read().clone();
        if let Some(active) = cur.active_profile.as_deref() {
            if next.active_profile.as_deref() != Some(active) {
                self.profiles
                    .sync(active, &cur.routing_profile(active))
                    .context(notices::PROFILE_BACKUP)?;
            }
        } else if has_unarchived_routing(&cur) {
            create_backup(&self.profiles, &cur)?;
        }
        Ok(())
    }

    /// Switch the routing subset to a saved snapshot inside one commit.
    ///
    /// The target is loaded and validated before anything is staged; the
    /// previous routing is archived *before* the commit so a cancelled switch
    /// never loses it; `commit` then performs the single durable write plus
    /// the engine transition. Any failure leaves the live configuration as it
    /// was, and the session lock serializes this against every other command.
    pub(super) fn switch_profile(&self, session: &Session, id: &str) -> Result<SwitchReport> {
        let target = self.profiles.load(id)?;
        let cur = self.config.read().clone();
        if cur.active_profile.as_deref() == Some(id) {
            return Ok(SwitchReport { backup_name: None });
        }
        let mut backup_name = None;
        if let Some(active) = cur.active_profile.clone() {
            // Write-through normally keeps this file current; sync once more so
            // the snapshot on disk matches exactly what we are leaving. A sync
            // failure cancels the switch rather than losing the old routing.
            self.profiles
                .sync(&active, &cur.routing_profile(&active))
                .context(notices::PROFILE_BACKUP)?;
        } else if has_unarchived_routing(&cur) {
            backup_name = Some(create_backup(&self.profiles, &cur)?.1);
        }
        let mut candidate = cur.with_routing(&target);
        candidate.active_profile = Some(id.to_string());
        self.commit(session, candidate)?;
        Ok(SwitchReport { backup_name })
    }
}

/// Archive never-saved routing under a timestamped name, suffixing a sequence
/// number on collision. Returns `(id, name)` of the created profile.
pub(super) fn create_backup(library: &ProfileLibrary, cur: &AppConfig) -> Result<(String, String)> {
    let stamp = chrono::Local::now().format("%Y-%m-%d %H:%M").to_string();
    let base = crate::i18n::runtime::backup_name(stamp);
    for seq in 1..=proxyfilter_core::MAX_PROFILES {
        let name = if seq == 1 {
            base.clone()
        } else {
            format!("{base} ({seq})")
        };
        if library.name_in_use(&name)? {
            continue;
        }
        match library.create(&name, &cur.routing_profile(&name)) {
            Ok(id) => return Ok((id, name)),
            // Lost a same-name race between the check and the create.
            Err(_) if library.name_in_use(&name)? => continue,
            Err(error) => return Err(error),
        }
    }
    Err(anyhow!(notices::PROFILE_LIMIT))
}
