//! Keep the first backup across listener changes and only undo our own writes.
use super::SystemProxySnapshot as Snapshot;
use anyhow::{ensure, Result};

#[derive(Default)]
pub(super) struct Ownership {
    original: Option<Snapshot>,
    written: Option<Snapshot>,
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

    /// Ownership left by a run that never restored.
    pub(super) fn resumed(original: Snapshot, written: Option<Snapshot>) -> Self {
        Self {
            original: Some(original),
            written,
            recovery_pending: false,
        }
    }

    /// The platform writes against the very snapshot we checked and returns
    /// the verified readback. A later independent read could adopt another app's settings.
    pub(super) fn apply(
        &mut self,
        read: impl Fn() -> Result<Snapshot>,
        write: impl FnOnce(&Snapshot) -> Result<Snapshot>,
        restore: impl FnOnce(&Snapshot) -> Result<()>,
    ) -> Result<()> {
        ensure!(!self.recovery_pending, "系统代理尚未恢复，请先重试恢复");
        let before = read()?;
        if self.written.as_ref().is_some_and(|s| s != &before) {
            *self = Self::default();
            anyhow::bail!("系统代理已在其他程序中更改");
        }
        match write(&before) {
            Ok(installed) => {
                self.original.get_or_insert(before);
                self.written = Some(installed);
                Ok(())
            }
            Err(err) => {
                // A failed retarget must first try to return to the previous listener.
                if restore(&before).is_err() {
                    self.original.get_or_insert(before);
                    self.written = read().ok();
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
        let Some(original) = self.original.as_ref() else {
            return Ok(());
        };
        let current = read()?;
        if current != *original {
            // An unreadable partial write is not permission to force a restore.
            let written = self
                .written
                .as_ref()
                .ok_or_else(|| anyhow::anyhow!("无法确认系统代理归属，请核对系统设置"))?;
            if current == *written {
                if let Err(err) = restore(original) {
                    // A platform may have restored only a subset of the keys.
                    if let Ok(partial) = read() {
                        self.written = Some(partial);
                    }
                    self.recovery_pending = true;
                    return Err(err);
                }
            }
        }
        *self = Self::default();
        Ok(())
    }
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
