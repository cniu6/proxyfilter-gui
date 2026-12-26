use super::*;
use std::fs;
use tempfile::tempdir;

fn logs(dir: &Path) -> Vec<String> {
    fs::read_dir(dir.join("logs"))
        .unwrap()
        .map(|f| fs::read_to_string(f.unwrap().path()).unwrap())
        .collect()
}

#[test]
fn reported_problems_show_in_the_live_memory_log() {
    let dir = tempdir().unwrap();
    let ring = Arc::<MemoryLogRing>::default();
    let journal = Journal::open(dir.path(), 14).mirror_into(Arc::clone(&ring));
    let problem = Problem::new(|| "fixed sentence", "PF5403");
    journal.report(problem);
    // The window reports the same failure again right after the runtime.
    journal.report(problem);
    journal.notice(Problem::new(|| "put right", "PF1007"));
    // A bare code, such as an engine event, stays on disk only.
    journal.record("PF1008");
    let entries = ring.snapshot("", None, 10).entries;
    let seen: Vec<_> = entries
        .iter()
        .rev()
        .map(|e| (e.level, e.target.as_str(), e.message.as_str()))
        .collect();
    assert_eq!(
        seen,
        [
            (MemLogLevel::Error, "PF5403", "fixed sentence"),
            (MemLogLevel::Warn, "PF1007", "put right"),
        ]
    );
}

#[test]
fn preserve_unrelated_files_and_reject_untrusted_text() {
    let dir = tempdir().unwrap();
    let journal = Journal::open(dir.path(), 0);
    assert!(journal.available());
    assert_eq!(journal.inner.days.load(Ordering::Relaxed), DEFAULT_DAYS);
    for input in [
        "",
        "PF9000",
        "PF1234x",
        "PF123\n",
        "PF١٢",
        "PF1234\nPF5001",
        "secret@host",
        "127.0.0.1:53",
        "PFabcd",
        "pf0001",
    ] {
        journal.record(input);
    }
    journal.record("PF0000");
    journal.record("PF9999");
    journal.set_retention(1).unwrap();
    let files = logs(dir.path());
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].lines().count(), 3);
    for (line, expected) in files[0].lines().skip(1).zip(["PF0000", "PF9999"]) {
        let parts: Vec<_> = line.split_whitespace().collect();
        assert_eq!(parts.len(), 4);
        assert_eq!(parts[0].len(), 20);
        assert_eq!(parts[1], crate::VERSION);
        assert!(matches!(parts[2], "debug" | "release"));
        assert_eq!(parts[3], expected);
    }
    for days in [0, 91, u16::MAX] {
        assert!(journal.set_retention(days).is_err());
    }
    journal.set_retention(90).unwrap();
    let root = dir.path().join("logs");
    for name in [
        "notes.log",
        "proxyfilter-panic-20000301-00000000.log",
        "proxyfilter-error-20260101-0.log",
        "proxyfilter-error-20000301-00000000.log.bak",
    ] {
        fs::write(root.join(name), "untouched").unwrap();
    }
    journal.inner.crash();
    journal.clear().unwrap();
    assert_eq!(logs(dir.path()), vec!["untouched"; 4]);
    journal.close();
    assert!(!journal.available());
    assert!(journal.set_retention(14).is_err());
    assert!(journal.clear().is_err());
    journal.record("PF0000");
    journal.inner.crash();
    assert_eq!(logs(dir.path()), vec!["untouched"; 4]);
}

#[test]
fn concurrent_bursts_are_limited_and_clear_orders_previous_writes() {
    let dir = tempdir().unwrap();
    let journal = Arc::new(Journal::open(dir.path(), 14));
    // Keep one deterministic rate window even on a loaded CI runner.
    journal.worker.lock().as_mut().unwrap().since = Instant::now() + Duration::from_secs(60);
    thread::scope(|scope| {
        for _ in 0..8 {
            scope.spawn(|| {
                for _ in 0..1_000 {
                    journal.record("PF1000");
                }
            });
        }
    });
    journal.set_retention(14).unwrap();
    let total: usize = logs(dir.path())
        .iter()
        .map(|text| text.matches("PF1000").count())
        .sum();
    assert!((1..=PER_SECOND).contains(&total));
    journal.clear().unwrap();
    assert!(logs(dir.path()).is_empty());
    journal.worker.lock().as_mut().unwrap().since = Instant::now() - Duration::from_secs(2);
    journal.record("PF1001");
    journal.close();
    let files = logs(dir.path());
    assert_eq!(files.len(), 1);
    assert!(!files[0].contains("PF1000"));
    assert!(files[0].contains("PF1001"));
}

#[test]
fn bad_storage_never_blocks_startup_and_can_recover() {
    let dir = tempdir().unwrap();
    let root = dir.path().join("logs");
    fs::write(&root, "foreign").unwrap();
    let journal = Journal::open(dir.path(), 14);
    assert!(!journal.available());
    journal.record("PF0001");
    assert!(journal.clear().is_err());
    assert_eq!(fs::read_to_string(&root).unwrap(), "foreign");
    fs::remove_file(&root).unwrap();
    journal.clear().unwrap();
    assert!(journal.available());
    journal.record("PF1234");
    journal.close();
    assert_eq!(logs(dir.path()).len(), 1);
}

#[cfg(unix)]
#[test]
fn linked_journal_directory_is_untouched() {
    let outside = tempdir().unwrap();
    let dir = tempdir().unwrap();
    std::os::unix::fs::symlink(outside.path(), dir.path().join("logs")).unwrap();
    let journal = Journal::open(dir.path(), 14);
    assert!(!journal.available());
    assert!(journal.clear().is_err());
    journal.inner.crash();
    journal.close();
    assert_eq!(fs::read_dir(outside.path()).unwrap().count(), 0);
}

#[test]
fn panic_hook_is_synchronous_private_and_independent_of_the_worker() {
    // Only the isolated child process installs a global hook. Even in a panic
    // while holding the submission lock, it never blocks or prints the payload.
    const CHILD: &str = "PROXYFILTER_JOURNAL_CHILD_54AE";
    if std::env::var_os(CHILD).is_some() {
        let journal = Arc::new(Journal::open(Path::new("."), 14));
        journal.install_panic_hook();
        let _locked = journal.worker.lock();
        panic!("synthetic-private-test-payload");
    }
    let dir = tempdir().unwrap();
    let child = std::process::Command::new(std::env::current_exe().unwrap())
        .current_dir(dir.path())
        .env(CHILD, "1")
        .args([
            "--exact",
            "journal::tests::panic_hook_is_synchronous_private_and_independent_of_the_worker",
            "--nocapture",
        ])
        .output()
        .unwrap();
    assert!(!child.status.success());
    for bytes in [child.stdout, child.stderr] {
        assert!(!String::from_utf8_lossy(&bytes).contains("synthetic-private-test-payload"));
    }
    let files = logs(dir.path());
    assert_eq!(files.len(), 1);
    assert!(files[0].starts_with("# PFJ1 panic "));
    assert!(files[0].ends_with("PF9000\n"));
    assert!(!files[0].contains("synthetic-private-test-payload"));
    assert!(!files[0].contains("tests.rs"));
}

#[test]
fn nested_crash_writes_skip_contention() {
    let dir = tempdir().unwrap();
    let journal = Journal::open(dir.path(), 14);
    let guard = journal.inner.panic_write.lock();
    journal.inner.crash();
    drop(guard);
    assert!(logs(dir.path()).is_empty());
}
