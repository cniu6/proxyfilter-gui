//! Keep the first backup across listener changes and only undo our own writes.
use super::{SystemProxySnapshot as Snapshot, SystemProxyTarget};
use anyhow::{ensure, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum RestoreOutcome {
    Nothing,
    Restored,
    LeftAlone,
}

enum RestorePlan {
    AlreadyOriginal,
    LeftAlone,
    Unverifiable,
    Restore(Box<Snapshot>),
}

#[derive(Default)]
pub(super) struct Ownership {
    original: Option<Snapshot>,
    written: Option<Snapshot>,
    pending_target: Option<SystemProxyTarget>,
    recovery_pending: bool,
}

impl Ownership {
    pub(super) fn held(&self) -> bool {
        self.original.is_some()
    }

    /// What a later run needs to undo our write: the backup and our readback.
    pub(super) fn record(&self) -> Option<(Snapshot, Option<Snapshot>)> {
        Some((self.original.clone()?, self.written.clone()))
    }

    pub(super) fn pending_target(&self) -> Option<&SystemProxyTarget> {
        self.pending_target.as_ref()
    }

    /// Ownership left by a run that never restored.
    #[cfg(test)]
    pub(super) fn resumed(original: Snapshot, written: Option<Snapshot>) -> Self {
        Self::resumed_pending(original, written, None)
    }

    /// Ownership left by a run that never restored, optionally with an in-flight
    /// write-ahead target.
    pub(super) fn resumed_pending(
        original: Snapshot,
        written: Option<Snapshot>,
        pending_target: Option<SystemProxyTarget>,
    ) -> Self {
        Self {
            original: Some(original),
            written,
            pending_target,
            recovery_pending: false,
        }
    }

    #[cfg(test)]
    pub(super) fn apply(
        &mut self,
        read: impl Fn() -> Result<Snapshot>,
        write: impl FnOnce(&Snapshot) -> Result<Snapshot>,
        restore: impl FnOnce(&Snapshot) -> Result<()>,
    ) -> Result<()> {
        self.apply_with_wal(read, |_, _| {}, write, restore)
    }

    /// The platform writes against the very snapshot we checked and returns
    /// the verified readback. A later independent read could adopt another app's settings.
    /// `before_write` persists a write-ahead journal before any OS mutation begins.
    pub(super) fn apply_with_wal(
        &mut self,
        read: impl Fn() -> Result<Snapshot>,
        before_write: impl FnOnce(&Snapshot, Option<&Snapshot>),
        write: impl FnOnce(&Snapshot) -> Result<Snapshot>,
        restore: impl FnOnce(&Snapshot) -> Result<()>,
    ) -> Result<()> {
        ensure!(!self.recovery_pending, "系统代理尚未恢复，请先重试恢复");
        let before = read()?;
        if self
            .written
            .as_ref()
            .is_some_and(|w| !still_owned(w, &before))
        {
            *self = Self::default();
            anyhow::bail!("系统代理已在其他程序中更改");
        }
        let wal_original = match self.original.as_ref() {
            Some(existing) => merged_original(existing, &before),
            None => before.clone(),
        };
        before_write(&wal_original, self.written.as_ref());
        match write(&before) {
            Ok(installed) => {
                self.original = Some(wal_original);
                self.written = Some(installed);
                self.pending_target = None;
                Ok(())
            }
            Err(err) => {
                // A failed retarget must first try to return to the previous listener.
                if restore(&before).is_err() {
                    self.original = Some(wal_original);
                    self.written = read().ok();
                    self.pending_target = None;
                    self.recovery_pending = true;
                }
                Err(err)
            }
        }
    }

    pub(super) fn restore(
        &mut self,
        read: impl Fn() -> Result<Snapshot>,
        restore: impl FnOnce(&Snapshot) -> Result<()>,
    ) -> Result<()> {
        self.restore_with_outcome(read, restore, false).map(|_| ())
    }

    pub(super) fn restore_with_outcome(
        &mut self,
        read: impl Fn() -> Result<Snapshot>,
        restore: impl FnOnce(&Snapshot) -> Result<()>,
        drop_unverifiable: bool,
    ) -> Result<RestoreOutcome> {
        let Some(original) = self.original.as_ref() else {
            return Ok(RestoreOutcome::Nothing);
        };
        let current = read()?;
        match compute_restore_plan(
            original,
            self.written.as_ref(),
            self.pending_target.as_ref(),
            &current,
        ) {
            RestorePlan::AlreadyOriginal => {
                *self = Self::default();
                Ok(RestoreOutcome::Nothing)
            }
            RestorePlan::LeftAlone => {
                *self = Self::default();
                Ok(RestoreOutcome::LeftAlone)
            }
            RestorePlan::Unverifiable => {
                if drop_unverifiable {
                    *self = Self::default();
                    Ok(RestoreOutcome::LeftAlone)
                } else {
                    anyhow::bail!("无法确认系统代理归属，请核对系统设置");
                }
            }
            RestorePlan::Restore(target_snapshot) => {
                if let Err(err) = restore(&target_snapshot) {
                    // A platform may have restored only a subset of the keys or services.
                    if let Ok(partial) = read() {
                        update_after_partial_restore(self, &target_snapshot, partial);
                    }
                    self.recovery_pending = true;
                    return Err(err);
                }
                *self = Self::default();
                Ok(RestoreOutcome::Restored)
            }
        }
    }
}

fn still_owned(written: &Snapshot, current: &Snapshot) -> bool {
    #[cfg(target_os = "macos")]
    {
        if !written.macos_services.is_empty() || !current.macos_services.is_empty() {
            return super::unix::macos::still_owns_live_services(
                &written.macos_services,
                &current.macos_services,
            );
        }
    }
    written == current
}

fn merged_original(existing: &Snapshot, before: &Snapshot) -> Snapshot {
    #[cfg(target_os = "macos")]
    {
        if !existing.macos_services.is_empty() || !before.macos_services.is_empty() {
            let mut merged = existing.clone();
            super::unix::macos::merge_new_originals(
                &mut merged.macos_services,
                &before.macos_services,
            );
            return merged;
        }
    }
    #[cfg(not(target_os = "macos"))]
    let _ = before;
    existing.clone()
}

fn update_after_partial_restore(
    owner: &mut Ownership,
    target_snapshot: &Snapshot,
    partial: Snapshot,
) {
    #[cfg(target_os = "macos")]
    {
        if !target_snapshot.macos_services.is_empty() {
            let names: std::collections::BTreeSet<String> = target_snapshot
                .macos_services
                .iter()
                .map(|s| s.service.clone())
                .collect();
            owner.original = Some(target_snapshot.clone());
            owner.written = Some(Snapshot {
                macos_services: super::unix::macos::filter_services(
                    &partial.macos_services,
                    &names,
                ),
                ..Default::default()
            });
            owner.pending_target = None;
            return;
        }
    }
    #[cfg(not(target_os = "macos"))]
    let _ = target_snapshot;
    owner.written = Some(partial);
    owner.pending_target = None;
}

fn compute_restore_plan(
    original: &Snapshot,
    written: Option<&Snapshot>,
    pending_target: Option<&SystemProxyTarget>,
    current: &Snapshot,
) -> RestorePlan {
    #[cfg(target_os = "macos")]
    {
        let has_services = !original.macos_services.is_empty()
            || written.is_some_and(|w| !w.macos_services.is_empty())
            || !current.macos_services.is_empty();
        if has_services {
            return match super::unix::macos::plan_restore(
                &original.macos_services,
                written.map(|w| w.macos_services.as_slice()),
                pending_target,
                &current.macos_services,
            ) {
                super::unix::macos::MacosRestorePlan::AlreadyOriginal => {
                    RestorePlan::AlreadyOriginal
                }
                super::unix::macos::MacosRestorePlan::LeftAlone => RestorePlan::LeftAlone,
                super::unix::macos::MacosRestorePlan::Unverifiable => RestorePlan::Unverifiable,
                super::unix::macos::MacosRestorePlan::Restore(services) => {
                    RestorePlan::Restore(Box::new(Snapshot {
                        macos_services: services,
                        ..Default::default()
                    }))
                }
            };
        }
    }

    if current == original {
        return RestorePlan::AlreadyOriginal;
    }
    if written == Some(current) {
        return RestorePlan::Restore(Box::new(original.clone()));
    }
    if let Some(target) = pending_target {
        let base = written.unwrap_or(original);
        return if snapshot_matches_pending_transaction(base, target, current) {
            RestorePlan::Restore(Box::new(original.clone()))
        } else {
            RestorePlan::LeftAlone
        };
    }
    if written.is_none() {
        RestorePlan::Unverifiable
    } else {
        RestorePlan::LeftAlone
    }
}

fn generic_matches_pending(
    base: &Snapshot,
    target: &SystemProxyTarget,
    current: &Snapshot,
) -> bool {
    let SystemProxyTarget::Manual { server, bypass } = target;
    let target_server = server.trim();
    let target_bypass = {
        let trimmed = bypass.trim();
        (!trimmed.is_empty()).then_some(trimmed)
    };
    (current.enabled == base.enabled || current.enabled)
        && (current.server == base.server || current.server.as_deref() == Some(target_server))
        && (current.bypass == base.bypass || current.bypass.as_deref() == target_bypass)
        && (current.pac_url == base.pac_url || current.pac_url.is_none())
}

fn snapshot_matches_pending_transaction(
    base: &Snapshot,
    target: &SystemProxyTarget,
    current: &Snapshot,
) -> bool {
    #[cfg(target_os = "linux")]
    {
        if base.linux_gnome.is_some() || base.linux_kde.is_some() {
            let gnome_ok = match (&base.linux_gnome, &current.linux_gnome) {
                (Some(b), Some(c)) => super::unix::gnome::snapshot_matches_pending(b, target, c),
                (None, None) => true,
                _ => false,
            };
            let kde_ok = match (&base.linux_kde, &current.linux_kde) {
                (Some(b), Some(c)) => super::unix::kde_matches_pending(b, target, c),
                (None, None) => true,
                _ => false,
            };
            return gnome_ok && kde_ok;
        }
    }
    generic_matches_pending(base, target, current)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    fn state(server: &str) -> Snapshot {
        Snapshot {
            server: Some(server.into()),
            enabled: true,
            ..Default::default()
        }
    }

    #[test]
    fn switching_ports_keeps_the_first_backup_and_failed_restore_is_retryable() {
        let mut owner = Ownership::default();
        let system = RefCell::new(state("original"));
        let read = || Ok(system.borrow().clone());
        for name in ["first", "second"] {
            owner
                .apply(
                    read,
                    |before| {
                        assert_eq!(*before, *system.borrow());
                        system.replace(state(name));
                        read()
                    },
                    |_| unreachable!(),
                )
                .unwrap();
        }
        assert!(owner
            .restore(read, |_| {
                system.replace(state("partly restored"));
                anyhow::bail!("denied")
            })
            .is_err());
        assert!(owner.held());
        owner
            .restore(read, |s| {
                system.replace(s.clone());
                Ok(())
            })
            .unwrap();
        assert!(!owner.held());
        assert_eq!(system.into_inner(), state("original"));
    }

    #[test]
    fn external_change_survives_automatic_retargeting_and_shutdown() {
        for retarget in [false, true] {
            let mut owner = Ownership::default();
            let system = RefCell::new(state("original"));
            let read = || Ok(system.borrow().clone());
            owner
                .apply(
                    read,
                    |_| {
                        system.replace(state("ours"));
                        read()
                    },
                    |_| unreachable!(),
                )
                .unwrap();
            system.replace(state("other"));
            if retarget {
                assert!(owner
                    .apply(read, |_| unreachable!(), |_| unreachable!())
                    .is_err());
            }
            owner.restore(read, |_| unreachable!()).unwrap();
            assert!(!owner.held());
            assert_eq!(system.into_inner(), state("other"));
        }
    }

    #[test]
    fn partial_apply_attempts_immediate_recovery() {
        let mut owner = Ownership::default();
        let system = RefCell::new(state("original"));
        let result = owner.apply(
            || Ok(system.borrow().clone()),
            |_| {
                system.replace(state("partial"));
                anyhow::bail!("write failed")
            },
            |s| {
                system.replace(s.clone());
                Ok(())
            },
        );
        assert!(result.is_err());
        assert!(!owner.held());
        assert_eq!(system.into_inner(), state("original"));
    }

    #[test]
    fn retry_after_partial_apply_respects_later_external_changes() {
        for external in [false, true] {
            let mut owner = Ownership::default();
            let system = RefCell::new(state("original"));
            let read = || Ok(system.borrow().clone());
            assert!(owner
                .apply(
                    read,
                    |_| {
                        system.replace(state("partial"));
                        anyhow::bail!("write failed")
                    },
                    |_| anyhow::bail!("restore failed")
                )
                .is_err());
            assert!(owner
                .apply(read, |_| unreachable!(), |_| unreachable!())
                .is_err());
            assert!(owner.held(), "retargeting discarded the only backup");
            if external {
                system.replace(state("external"));
            }
            owner
                .restore(read, |snapshot| {
                    assert!(!external, "overwrote a later change");
                    system.replace(snapshot.clone());
                    Ok(())
                })
                .unwrap();
            assert!(!owner.held());
            assert_eq!(
                system.into_inner(),
                state(if external { "external" } else { "original" })
            );
        }
    }

    #[test]
    fn unreadable_failed_recovery_never_forces_a_write() {
        let mut owner = Ownership::default();
        let first = std::cell::Cell::new(true);
        assert!(owner
            .apply(
                || {
                    ensure!(first.replace(false), "unavailable");
                    Ok(state("original"))
                },
                |_| anyhow::bail!("partial"),
                |_| anyhow::bail!("denied")
            )
            .is_err());
        assert!(owner
            .restore(|| Ok(state("other")), |_| unreachable!())
            .is_err());
        assert!(owner.held());
        owner
            .restore(|| Ok(state("original")), |_| unreachable!())
            .unwrap();
        assert!(!owner.held());
    }
}
