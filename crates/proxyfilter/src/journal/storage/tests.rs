use super::*;
use tempfile::{tempdir, TempDir};

const MARCH: Stamp = Stamp(951_868_800);
const ERROR: Kind = Kind::Errors;

fn directory() -> (TempDir, std::path::PathBuf) {
    let dir = tempdir().unwrap();
    let root = dir.path().join("logs");
    ensure_dir(&root).unwrap();
    (dir, root)
}

fn seed(root: &Path, kind: Kind, date: u32, slot: u32, bytes: u64) -> std::path::PathBuf {
    let key = Key { date, slot };
    let path = root.join(key.name(kind));
    let mut file = File::create_new(&path).unwrap();
    file.write_all(key.marker(kind).as_bytes()).unwrap();
    file.set_len(bytes).unwrap();
    path
}

#[test]
fn rotates_by_utc_day_and_size_without_reusing_foreign_files() {
    let (_dir, root) = directory();
    let first = seed(&root, ERROR, 20000229, 0, 100);
    let foreign = root.join("proxyfilter-error-20000301-00000000.log");
    fs::write(&foreign, b"not an application journal").unwrap();
    Archive::scan(&root, ERROR, MARCH)
        .unwrap()
        .append(MARCH, 14, "PF1001")
        .unwrap();
    assert_eq!(fs::metadata(first).unwrap().len(), 100);
    let new = root.join("proxyfilter-error-20000301-00000001.log");
    assert!(fs::read_to_string(&new)
        .unwrap()
        .contains("2000-03-01T00:00:00Z"));
    File::options()
        .write(true)
        .open(&new)
        .unwrap()
        .set_len(MIB - 2)
        .unwrap();
    Archive::scan(&root, ERROR, MARCH)
        .unwrap()
        .append(MARCH, 14, "PF1002")
        .unwrap();
    assert_eq!(fs::metadata(&new).unwrap().len(), MIB - 2);
    assert_eq!(
        fs::read_to_string(foreign).unwrap(),
        "not an application journal"
    );
    let next = root.join("proxyfilter-error-20000301-00000002.log");
    assert!(fs::read_to_string(next).unwrap().contains("PF1002"));
}

#[test]
fn caps_each_file_and_both_lanes_before_an_append() {
    let (_dir, root) = directory();
    for kind in [ERROR, Kind::Panic] {
        for slot in 0..10 {
            seed(&root, kind, MARCH.date(), slot, MIB);
        }
        let large = seed(&root, kind, MARCH.date(), 10, MIB + 1);
        Archive::scan(&root, kind, MARCH)
            .unwrap()
            .append(MARCH, 90, "PF1234")
            .unwrap();
        let files = Archive::scan(&root, kind, MARCH).unwrap().files;
        assert!(files.iter().all(|(_, bytes)| *bytes <= MIB));
        assert!(files.iter().map(|(_, bytes)| bytes).sum::<u64>() <= kind.budget());
        assert_eq!(files.last().unwrap().0.slot, 11);
        assert!(!large.exists());
        assert!(!root
            .join(
                Key {
                    date: MARCH.date(),
                    slot: 0
                }
                .name(kind)
            )
            .exists());
    }
    let total: u64 = fs::read_dir(root)
        .unwrap()
        .map(|e| e.unwrap().metadata().unwrap().len())
        .sum();
    assert!(total <= 8 * MIB);
}

#[test]
fn startup_and_retention_change_remove_only_expired_owned_files() {
    use super::super::Journal;
    let (dir, root) = directory();
    for kind in [ERROR, Kind::Panic] {
        seed(&root, kind, Stamp::now().cutoff(15), 0, 200);
        seed(&root, kind, Stamp::now().cutoff(14), 0, 200);
    }
    let journal = Journal::open(dir.path(), 14);
    assert!(journal.available());
    assert_eq!(fs::read_dir(&root).unwrap().count(), 2);
    journal.set_retention(7).unwrap();
    assert_eq!(fs::read_dir(&root).unwrap().count(), 0);
    seed(&root, ERROR, MARCH.date(), 0, 300);
    seed(&root, Kind::Panic, MARCH.date(), 0, 300);
    journal.record("PF1001");
    journal.close();
    assert_eq!(fs::read_dir(root).unwrap().count(), 1);
}

#[test]
fn refuse_hard_links_even_when_name_and_marker_match() {
    use super::super::Journal;
    let (dir, root) = directory();
    let original = seed(dir.path(), ERROR, MARCH.date(), 0, 200);
    let link = root.join(original.file_name().unwrap());
    fs::hard_link(&original, &link).unwrap();
    let journal = Journal::open(dir.path(), 14);
    assert!(!journal.available());
    assert!(journal.clear().is_err());
    journal.record("PF1234");
    journal.close();
    assert_eq!(fs::metadata(link).unwrap().len(), 200);
    assert_eq!(fs::metadata(original).unwrap().len(), 200);
}

#[test]
fn clock_rollback_reuses_current_day_file_instead_of_creating_one_per_event() {
    let (_dir, root) = directory();
    let future = Stamp(MARCH.0 + 86_400);
    Archive::scan(&root, ERROR, future)
        .unwrap()
        .append(future, 14, "PF1001")
        .unwrap();
    // Roll back to MARCH and log multiple events.
    for code in ["PF1002", "PF1003", "PF1004"] {
        Archive::scan(&root, ERROR, MARCH)
            .unwrap()
            .append(MARCH, 14, code)
            .unwrap();
    }
    let count = fs::read_dir(&root).unwrap().count();
    assert_eq!(count, 2, "expected 1 future file + 1 reused MARCH file");
    let today = root.join(
        Key {
            date: MARCH.date(),
            slot: 0,
        }
        .name(ERROR),
    );
    let body = fs::read_to_string(today).unwrap();
    assert!(body.contains("PF1002") && body.contains("PF1003") && body.contains("PF1004"));
}
