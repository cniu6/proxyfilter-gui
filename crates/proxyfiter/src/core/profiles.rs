//! Saved routing snapshots ("profiles") layered on the committed configuration.
//!
//! Reads (`list_profiles`, `active_profile`, `export_profile`) never take the
//! session lock, so they are safe on a UI timer tick. Mutations run inside
//! `sync` like every other command. Every successful `commit` write-throughs
//! the active profile's file; a write failure is reported via `diagnostic`
//! without failing the commit that already happened.

use super::lifecycle::CLOSED;
use super::{CommandState, Lifecycle, Session, UnifiedCore};
use anyhow::{anyhow, ensure, Result};
use proxyfiter_core::{
    export_profile_string, AppConfig, ExportFormat, ProfileInfo, ProfileLibrary, RoutingProfile,
    RuleAction,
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
        ensure!(self.command_state() != CommandState::Closing, CLOSED);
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
                    Err(cleanup) => {
                        Err(error.context(format!("同时清理孤儿档案失败：{cleanup:#}")))
                    }
                };
            }
            Ok(id)
        })
    }

    /// Replace the routing subset with a saved snapshot inside one commit.
    /// Local settings (listener, engine, protection, PAC, ...) are preserved.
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
                "无法删除当前使用的档案，请先切换到其他档案"
            );
            state.profiles.delete(id)
        })
    }

    /// Store an already-decoded routing snapshot under `name` without making
    /// it active. Used by profile import; returns the new profile ID.
    pub fn import_profile(&self, name: &str, profile: RoutingProfile) -> Result<String> {
        self.profiles_ready()?;
        self.lifecycle.profiles.create(name, &profile)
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
}

impl Lifecycle {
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
                .map_err(|error| anyhow!("无法保存当前档案，已取消切换：{error:#}"))?;
        } else if !cur.proxies.is_empty()
            || !cur.rules.is_empty()
            || cur.default_action != RuleAction::Direct
        {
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
fn create_backup(library: &ProfileLibrary, cur: &AppConfig) -> Result<(String, String)> {
    let stamp = chrono::Local::now().format("%Y-%m-%d %H:%M").to_string();
    for seq in 1..=proxyfiter_core::MAX_PROFILES {
        let name = if seq == 1 {
            format!("切换前备份 {stamp}")
        } else {
            format!("切换前备份 {stamp} ({seq})")
        };
        if library.name_in_use(&name)? {
            continue;
        }
        match library.create(&name, &cur.routing_profile(&name)) {
            Ok(id) => return Ok((id, name)),
            // Lost a same-name race between the check and the create.
            Err(error) if format!("{error:#}").contains("名称已存在") => continue,
            Err(error) => return Err(error),
        }
    }
    Err(anyhow!("档案数量已达上限，无法创建切换前备份"))
}
