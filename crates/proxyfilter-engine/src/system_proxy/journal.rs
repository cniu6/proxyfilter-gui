//! A copy of the proxy backup on disk, so a run that was killed before it
//! could restore the system proxy is undone by the next start.

use super::ownership::{plan, Ownership, Plan};
use super::{SystemProxySnapshot as Snapshot, SystemProxyTarget};
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Serialize, Deserialize)]
struct Record {
    original: Snapshot,
    written: Option<Snapshot>,
    /// The proxy being written, until that write has been read back.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    target: Option<SystemProxyTarget>,
}

fn store(path: &Path, record: &Record) -> std::io::Result<()> {
    let bytes = serde_json::to_vec(record).map_err(std::io::Error::other)?;
    crate::leftovers::write_atomic(path, &bytes)
}

/// Note what is about to be written, so a run killed in the middle of the
/// write is still undone by the next start.
pub(super) fn save_intent(
    path: &Path,
    original: Snapshot,
    written: Option<Snapshot>,
    target: &SystemProxyTarget,
) {
    let record = Record {
        original,
        written,
        target: Some(target.clone()),
    };
    if let Err(err) = store(path, &record) {
        tracing::warn!(%err, "system proxy backup file could not be updated");
    }
}

/// Whether any proxy field already names `target`: an interrupted write leaves
/// only some of them set.
pub(super) fn points_at(target: &SystemProxyTarget, current: &Snapshot) -> bool {
    #[cfg(windows)]
    {
        let SystemProxyTarget::Manual { server, .. } = target;
        current.server.as_deref() == Some(server.trim())
    }
    #[cfg(target_os = "macos")]
    {
        let SystemProxyTarget::Manual { server, .. } = target;
        let Ok((host, port)) = super::split_host_port(server) else {
            return false;
        };
        let port = port.to_string();
        let ours = |h: &str, p: &str| {
            super::unix::host_equal(h, &host) && super::unix::port_equal(p, &port)
        };
        current.macos_services.iter().any(|s| {
            ours(&s.web_server, &s.web_port)
                || ours(&s.secure_server, &s.secure_port)
                || ours(&s.socks_server, &s.socks_port)
        })
    }
    #[cfg(target_os = "linux")]
    {
        let SystemProxyTarget::Manual { server, .. } = target;
        let Ok((host, port)) = super::split_host_port(server) else {
            return false;
        };
        let port = port.to_string();
        let ours = |h: &str, p: &str| {
            super::unix::host_equal(h, &host) && super::unix::port_equal(p, &port)
        };
        current.linux_gnome.as_ref().is_some_and(|g| {
            ours(&g.http_host, &g.http_port)
                || ours(&g.https_host, &g.https_port)
                || ours(&g.socks_host, &g.socks_port)
        }) || current
            .linux_kde
            .as_ref()
            .is_some_and(|k| super::unix::kde::points_at(target, k))
    }
    #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
    {
        let _ = (target, current);
        false
    }
}

/// Keep the file in step with what we own; nothing owned means no file.
pub(super) fn save(path: &Path, owner: &Ownership) {
    let result = match owner.record() {
        Some((original, written)) => store(
            path,
            &Record {
                original,
                written,
                target: None,
            },
        ),
        None => match std::fs::remove_file(path) {
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
            other => other,
        },
    };
    if let Err(err) = result {
        tracing::warn!(%err, "system proxy backup file could not be updated");
    }
}

/// Outcome of undoing a previous run's system proxy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Recovery {
    /// There was nothing left to undo.
    Nothing,
    /// The previous settings were put back.
    Restored,
    /// Someone changed the settings since; they were left alone.
    LeftAlone,
}

/// Undo a previous run's proxy only while the system still shows our write.
pub(super) fn recover(
    path: &Path,
    read: impl Fn(&Snapshot) -> Result<Snapshot>,
    restore: impl FnOnce(&Snapshot) -> Result<()>,
    ours: impl Fn(&SystemProxyTarget, &Snapshot) -> bool,
) -> Result<Recovery> {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Recovery::Nothing),
        Err(err) => return Err(err.into()),
    };
    let Ok(mut record) = serde_json::from_slice::<Record>(&bytes) else {
        tracing::warn!("unreadable system proxy backup file was discarded");
        let _ = std::fs::remove_file(path);
        return Ok(Recovery::Nothing);
    };
    let current = read(&record.original)?;
    // Killed mid-write: what is there now is as much of our write as got done.
    if record.target.as_ref().is_some_and(|t| ours(t, &current)) {
        record.written = Some(current.clone());
    }
    let outcome = match plan(&record.original, record.written.as_ref(), &current) {
        Plan::Nothing => Recovery::Nothing,
        Plan::Restore(_) => Recovery::Restored,
        Plan::Foreign => Recovery::LeftAlone,
        Plan::Unknown => {
            // Partial write whose readback failed cannot be verified for forced
            // restore; drop the unrecoverable journal instead of failing every boot.
            let _ = std::fs::remove_file(path);
            return Ok(Recovery::LeftAlone);
        }
    };
    let original = record.original.clone();
    let mut owner = Ownership::resumed(record.original, record.written);
    // The first read is the one judged above. A later one, after a failed
    // restore, must show what that restore left behind.
    let first = std::cell::Cell::new(Some(current));
    let result = owner.restore(|| first.take().map_or_else(|| read(&original), Ok), restore);
    // Only a write we can still recognise is worth another try.
    save(path, &owner);
    result.map(|()| outcome)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    fn state(server: &str) -> Snapshot {
        Snapshot {
            enabled: true,
            server: Some(server.into()),
            ..Default::default()
        }
    }

    fn owned(original: &str, written: &str) -> Ownership {
        Ownership::resumed(state(original), Some(state(written)))
    }

    #[test]
    fn a_killed_run_is_undone_only_while_its_write_is_still_there() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("system-proxy.json");
        for (now, expect, after) in [
            ("ours", Recovery::Restored, "original"),
            ("someone else", Recovery::LeftAlone, "someone else"),
            ("original", Recovery::Nothing, "original"),
        ] {
            save(&path, &owned("original", "ours"));
            assert!(path.exists());
            let system = RefCell::new(state(now));
            let got = recover(
                &path,
                |_| Ok(system.borrow().clone()),
                |s| {
                    system.replace(s.clone());
                    Ok(())
                },
                |_, _| false,
            )
            .unwrap();
            assert_eq!(got, expect, "{now}");
            assert_eq!(*system.borrow(), state(after));
            assert!(!path.exists(), "{now}: backup kept after recovery");
        }
    }

    #[test]
    fn a_failed_restore_keeps_the_backup_for_the_next_start() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("system-proxy.json");
        save(&path, &owned("original", "ours"));
        let err = recover(
            &path,
            |_| Ok(state("ours")),
            |_| anyhow::bail!("denied"),
            |_, _| false,
        );
        assert!(err.is_err());
        assert!(path.exists());
        assert_eq!(
            recover(
                &path,
                |_| Ok(state("original")),
                |_| unreachable!(),
                |_, _| false
            )
            .unwrap(),
            Recovery::Nothing
        );
        assert!(!path.exists());
    }

    #[test]
    fn a_half_done_restore_is_finished_by_the_next_start() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("system-proxy.json");
        save(&path, &owned("original", "ours"));
        let system = RefCell::new(state("ours"));
        let read = |_: &Snapshot| Ok(system.borrow().clone());
        assert!(recover(
            &path,
            read,
            |_| {
                system.replace(state("half restored"));
                anyhow::bail!("denied")
            },
            |_, _| false
        )
        .is_err());
        let got = recover(
            &path,
            read,
            |s| {
                system.replace(s.clone());
                Ok(())
            },
            |_, _| false,
        )
        .unwrap();
        assert_eq!(got, Recovery::Restored);
        assert_eq!(*system.borrow(), state("original"));
    }

    #[test]
    fn nothing_owned_removes_the_file_and_garbage_is_discarded() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("system-proxy.json");
        save(&path, &owned("a", "b"));
        save(&path, &Ownership::default());
        assert!(!path.exists());
        std::fs::write(&path, b"{not json").unwrap();
        assert_eq!(
            recover(&path, |_| unreachable!(), |_| unreachable!(), |_, _| false).unwrap(),
            Recovery::Nothing
        );
        assert!(!path.exists());
    }

    #[test]
    fn unrecoverable_written_none_journal_is_removed_instead_of_looping() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("system-proxy.json");
        let rec = Record {
            original: state("original"),
            written: None,
            target: None,
        };
        std::fs::write(&path, serde_json::to_vec(&rec).unwrap()).unwrap();
        assert_eq!(
            recover(
                &path,
                |_| Ok(state("something-else")),
                |_| unreachable!(),
                |_, _| false
            )
            .unwrap(),
            Recovery::LeftAlone
        );
        assert!(!path.exists());
    }

    #[test]
    fn a_run_killed_during_its_write_is_undone() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("system-proxy.json");
        let target = SystemProxyTarget::Manual {
            server: "127.0.0.1:17890".into(),
            bypass: String::new(),
        };
        for (now, expect, after) in [
            ("half written", Recovery::Restored, "original"),
            ("someone else", Recovery::LeftAlone, "someone else"),
        ] {
            save_intent(&path, state("original"), None, &target);
            let system = RefCell::new(state(now));
            let got = recover(
                &path,
                |_| Ok(system.borrow().clone()),
                |s| {
                    system.replace(s.clone());
                    Ok(())
                },
                |_, current| *current == state("half written"),
            )
            .unwrap();
            assert_eq!(got, expect, "{now}");
            assert_eq!(*system.borrow(), state(after));
            assert!(!path.exists(), "{now}");
        }
    }
}
