//! Keep ownership across listener changes. Tests inject a memory-backed OS.
use super::{SystemProxySnapshot as Snapshot, SystemProxyTarget as Target};
use anyhow::Result;

#[derive(Default)]
pub(super) struct Ownership {
    original: Option<Snapshot>,
    written: Option<Snapshot>,
}

impl Ownership {
    pub(super) fn held(&self) -> bool {
        self.original.is_some()
    }

    pub(super) fn apply(
        &mut self,
        target: &Target,
        read: impl Fn() -> Result<Snapshot>,
        write: impl FnOnce(&Target) -> Result<()>,
        restore: impl FnOnce(&Snapshot) -> Result<()>,
    ) -> Result<()> {
        let before = read()?;
        // An unrelated app or a user has taken ownership. Don't overwrite their settings
        // during an automatic update of our selected listener address.
        if self.written.as_ref().is_some_and(|s| s != &before) {
            *self = Self::default();
            anyhow::bail!("系统代理已在其他程序中更改");
        }
        let result = write(target).and_then(|()| read());
        match result {
            Ok(installed) => {
                self.original.get_or_insert(before);
                self.written = Some(installed);
                Ok(())
            }
            Err(err) => {
                // A platform can fail halfway through setting a list of services.
                if restore(&before).is_err() {
                    self.original.get_or_insert(before);
                    self.written = read().ok();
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
        let Some(original) = &self.original else {
            return Ok(());
        };
        let current = read()?;
        if self.written.as_ref().is_none_or(|s| s == &current) && current != *original {
            if let Err(err) = restore(original) {
                // Retain the original for retry even if only a subset was restored.
                self.written = read().ok();
                return Err(err);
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

    fn target() -> Target {
        Target::Manual {
            server: "127.0.0.1:5000".into(),
            bypass: String::new(),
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
                    &target(),
                    read,
                    |_| {
                        system.replace(state(name));
                        Ok(())
                    },
                    |_| unreachable!(),
                )
                .unwrap();
        }
        assert!(owner.restore(read, |_| anyhow::bail!("denied")).is_err());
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
                    &target(),
                    read,
                    |_| {
                        system.replace(state("ours"));
                        Ok(())
                    },
                    |_| unreachable!(),
                )
                .unwrap();
            system.replace(state("other"));
            if retarget {
                assert!(owner
                    .apply(&target(), read, |_| unreachable!(), |_| unreachable!())
                    .is_err());
            }
            owner.restore(read, |_| unreachable!()).unwrap();
            assert!(!owner.held());
        }
    }

    #[test]
    fn partial_apply_attempts_immediate_recovery() {
        let mut owner = Ownership::default();
        let system = RefCell::new(state("original"));
        let result = owner.apply(
            &target(),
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
}
