use super::RuntimeFiles;
use std::fs;

#[test]
fn staged_pair_is_locked_until_release_then_removed() {
    let dir = tempfile::tempdir().unwrap();
    let parent = dir.path().to_path_buf();
    let pair =
        RuntimeFiles::stage(dir, &[("first.dll", b"test"), ("other.sys", b"fixture")]).unwrap();
    let sibling = pair.dll.with_file_name("other.sys");
    assert_eq!(fs::read(&pair.dll).unwrap(), b"test");
    assert_eq!(fs::read(&sibling).unwrap(), b"fixture");
    assert!(fs::write(&sibling, b"changed").is_err());
    assert!(fs::remove_file(&pair.dll).is_err());
    drop(pair);
    assert!(!parent.exists());
}

#[test]
fn extraction_never_overwrites_an_existing_file() {
    let dir = tempfile::tempdir().unwrap();
    let parent = dir.path().to_path_buf();
    fs::write(parent.join("old.dll"), b"original").unwrap();
    let result = RuntimeFiles::stage(dir, &[("old.dll", b"new")]);
    let error = result.err().unwrap();
    assert_eq!(
        error.downcast_ref::<std::io::Error>().unwrap().kind(),
        std::io::ErrorKind::AlreadyExists
    );
    assert!(!parent.exists());
}
