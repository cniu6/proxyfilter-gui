//! A copy of the proxy backup on disk, so a run that was killed before it
//! could restore the system proxy is undone by the next start.

use super::ownership::{Ownership, RestoreOutcome};
use super::{SystemProxySnapshot as Snapshot, SystemProxyTarget};
use anyhow::{ensure, Result};
use serde::{Deserialize, Serialize};
use std::fs::OpenOptions;
use std::io::Read;
use std::path::Path;

const MAX_JOURNAL_BYTES: usize = 256 * 1024;

#[derive(Serialize, Deserialize)]
struct Record {
    original: Snapshot,
    written: Option<Snapshot>,
    /// Present while an `apply` or retarget write-ahead transaction is in flight.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pending_target: Option<SystemProxyTarget>,
}

fn write_record(path: &Path, record: &Record) {
    let result = serde_json::to_vec(record)
        .map_err(std::io::Error::other)
        .and_then(|bytes| crate::leftovers::write_atomic(path, &bytes));
    if let Err(err) = result {
        tracing::warn!(%err, "system proxy backup file could not be updated");
    }
}

/// Write a write-ahead record before mutating the OS system proxy, so a crash
/// mid-apply or mid-retarget can still be recognized and undone on next start.
pub(super) fn save_pending(
    path: &Path,
    original: &Snapshot,
    written: Option<&Snapshot>,
    target: &SystemProxyTarget,
) {
    write_record(
        path,
        &Record {
            original: original.clone(),
            written: written.cloned(),
            pending_target: Some(target.clone()),
        },
    );
}

/// Keep the file in step with what we own; nothing owned means no file.
pub(super) fn save(path: &Path, owner: &Ownership) {
    match owner.record() {
        Some((original, written)) => write_record(
            path,
            &Record {
                original,
                written,
                pending_target: owner.pending_target().cloned(),
            },
        ),
        None => {
            let result = match std::fs::remove_file(path) {
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
                other => other,
            };
            if let Err(err) = result {
                tracing::warn!(%err, "system proxy backup file could not be updated");
            }
        }
    }
}

/// Read the journal file safely: refuse symlinks/reparse points/FIFOs and bound
/// memory usage to [`MAX_JOURNAL_BYTES`].
fn read_journal_file(path: &Path) -> Result<Option<Vec<u8>>> {
    let mut opts = OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT;
        opts.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let file = match opts.open(path) {
        Ok(file) => file,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(err.into()),
    };
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Foundation::HANDLE;
        use windows_sys::Win32::Storage::FileSystem::{
            GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_REPARSE_POINT,
        };
        let mut info = std::mem::MaybeUninit::<BY_HANDLE_FILE_INFORMATION>::zeroed();
        // SAFETY: `file` is an open handle owned by this function and `info` is writable.
        if unsafe { GetFileInformationByHandle(file.as_raw_handle() as HANDLE, info.as_mut_ptr()) }
            == 0
        {
            return Err(std::io::Error::last_os_error().into());
        }
        // SAFETY: initialized by `GetFileInformationByHandle` on success.
        let info = unsafe { info.assume_init() };
        ensure!(
            info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT == 0,
            "refusing to read reparse point system proxy journal: {}",
            path.display()
        );
    }
    let meta = file.metadata()?;
    ensure!(
        meta.is_file(),
        "system proxy journal must be a regular file: {}",
        path.display()
    );
    let mut bytes = Vec::new();
    file.take(MAX_JOURNAL_BYTES as u64 + 1)
        .read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() <= MAX_JOURNAL_BYTES,
        "system proxy journal exceeds {MAX_JOURNAL_BYTES} bytes"
    );
    Ok(Some(bytes))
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

/// Undo a previous run's proxy only while the system still shows our write
/// (or an interrupted write-ahead transaction).
pub(super) fn recover(
    path: &Path,
    read: impl Fn(&Snapshot) -> Result<Snapshot>,
    restore: impl FnOnce(&Snapshot) -> Result<()>,
) -> Result<Recovery> {
    let Some(bytes) = read_journal_file(path)? else {
        return Ok(Recovery::Nothing);
    };
    let Ok(record) = serde_json::from_slice::<Record>(&bytes) else {
        tracing::warn!("unreadable system proxy backup file was discarded");
        let _ = std::fs::remove_file(path);
        return Ok(Recovery::Nothing);
    };
    let current = read(&record.original)?;
    // Return the already-captured snapshot only on the initial check; if a
    // partial restore fails, subsequent `read()` calls query live OS state so
    // the half-restored snapshot is saved instead of the stale pre-restore one.
    let cached = std::cell::Cell::new(Some(current));
    let reference = record.original.clone();
    let read_live_after_first = || match cached.take() {
        Some(snapshot) => Ok(snapshot),
        None => read(&reference),
    };
    let mut owner =
        Ownership::resumed_pending(record.original, record.written, record.pending_target);
    match owner.restore_with_outcome(read_live_after_first, restore, true) {
        Ok(outcome) => {
            save(path, &owner);
            Ok(match outcome {
                RestoreOutcome::Nothing => Recovery::Nothing,
                RestoreOutcome::Restored => Recovery::Restored,
                RestoreOutcome::LeftAlone => Recovery::LeftAlone,
            })
        }
        Err(err) => {
            // Only a write we can still recognise is worth another try.
            save(path, &owner);
            Err(err)
        }
    }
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
        let err = recover(&path, |_| Ok(state("ours")), |_| anyhow::bail!("denied"));
        assert!(err.is_err());
        assert!(path.exists());
        assert_eq!(
            recover(&path, |_| Ok(state("original")), |_| unreachable!()).unwrap(),
            Recovery::Nothing
        );
        assert!(!path.exists());
    }

    #[test]
    fn partial_restore_failure_rereads_live_state_for_next_boot() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("system-proxy.json");
        save(&path, &owned("original", "ours"));

        let system = RefCell::new(state("ours"));
        let reads = std::cell::Cell::new(0usize);
        let err = recover(
            &path,
            |_| {
                reads.set(reads.get() + 1);
                Ok(system.borrow().clone())
            },
            |_| {
                // Simulate restoring half of the keys before failing.
                system.replace(state("half-restored"));
                anyhow::bail!("partial failure")
            },
        );
        assert!(err.is_err());
        assert_eq!(reads.get(), 2, "must re-read live half-restored OS state");
        assert!(path.exists());

        // Next boot sees `half-restored` and completes the restore to `original`.
        let got = recover(
            &path,
            |_| Ok(system.borrow().clone()),
            |s| {
                system.replace(s.clone());
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(got, Recovery::Restored);
        assert_eq!(*system.borrow(), state("original"));
        assert!(!path.exists());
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
            recover(&path, |_| unreachable!(), |_| unreachable!()).unwrap(),
            Recovery::Nothing
        );
        assert!(!path.exists());
    }

    #[test]
    fn unrecoverable_written_none_journal_is_removed_instead_of_looping() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("system-proxy.json");
        // Legacy format without `pending_target` must still deserialize cleanly.
        let legacy = serde_json::json!({
            "original": state("original"),
            "written": null
        });
        std::fs::write(&path, serde_json::to_vec(&legacy).unwrap()).unwrap();
        assert_eq!(
            recover(&path, |_| Ok(state("something-else")), |_| unreachable!()).unwrap(),
            Recovery::LeftAlone
        );
        assert!(!path.exists());
    }

    #[test]
    fn write_ahead_journal_recovers_interrupted_apply_and_retarget() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("system-proxy.json");
        let original = Snapshot {
            bypass: Some("old-bypass".into()),
            pac_url: Some("http://old.pac".into()),
            ..Default::default()
        };
        let target1 = SystemProxyTarget::Manual {
            server: "127.0.0.1:17890".into(),
            bypass: "localhost".into(),
        };

        // 1. Crash mid-initial-apply: ProxyEnable + ProxyServer written, PAC/bypass still old.
        save_pending(&path, &original, None, &target1);
        let mut partial_apply = original.clone();
        partial_apply.enabled = true;
        partial_apply.server = Some("127.0.0.1:17890".into());
        let system = RefCell::new(partial_apply);
        let got = recover(
            &path,
            |_| Ok(system.borrow().clone()),
            |s| {
                system.replace(s.clone());
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(got, Recovery::Restored);
        assert_eq!(*system.borrow(), original);
        assert!(!path.exists());

        // 2. Crash mid-retarget from port 17890 to 17891.
        let written1 = Snapshot {
            enabled: true,
            server: Some("127.0.0.1:17890".into()),
            bypass: Some("localhost".into()),
            ..Default::default()
        };
        let target2 = SystemProxyTarget::Manual {
            server: "127.0.0.1:17891".into(),
            bypass: "localhost;127.*".into(),
        };
        save_pending(&path, &original, Some(&written1), &target2);
        let partial_retarget = Snapshot {
            enabled: true,
            server: Some("127.0.0.1:17891".into()),
            bypass: Some("localhost".into()),
            ..Default::default()
        };
        let system = RefCell::new(partial_retarget);
        let got = recover(
            &path,
            |_| Ok(system.borrow().clone()),
            |s| {
                system.replace(s.clone());
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(got, Recovery::Restored);
        assert_eq!(*system.borrow(), original);
        assert!(!path.exists());

        // 3. External proxy set after WAL crash must be left alone.
        save_pending(&path, &original, Some(&written1), &target2);
        let foreign = Snapshot {
            enabled: true,
            server: Some("10.0.0.2:8080".into()),
            ..Default::default()
        };
        assert_eq!(
            recover(&path, |_| Ok(foreign.clone()), |_| unreachable!()).unwrap(),
            Recovery::LeftAlone
        );
        assert!(!path.exists());
    }

    #[test]
    fn oversized_or_non_regular_journal_file_is_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let big = dir.path().join("big.json");
        std::fs::write(&big, vec![b' '; MAX_JOURNAL_BYTES + 1]).unwrap();
        assert!(recover(&big, |_| unreachable!(), |_| unreachable!()).is_err());

        let subdir = dir.path().join("as-dir.json");
        std::fs::create_dir(&subdir).unwrap();
        assert!(recover(&subdir, |_| unreachable!(), |_| unreachable!()).is_err());

        #[cfg(unix)]
        {
            let target = dir.path().join("real.json");
            std::fs::write(&target, b"{}").unwrap();
            let link = dir.path().join("link.json");
            std::os::unix::fs::symlink(&target, &link).unwrap();
            assert!(recover(&link, |_| unreachable!(), |_| unreachable!()).is_err());
        }
    }
}
