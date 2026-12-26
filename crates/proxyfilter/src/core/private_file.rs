//! Exported files that may hold passwords.

use std::io::Write;
use std::path::Path;

/// Write an export that may hold passwords: on Linux and macOS only its owner
/// can read it, also when it replaces an older file.
pub(crate) fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path)?;
    // A terminal or pipe named as the target keeps its own mode.
    if file.metadata()?.is_file() {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            // Fails on a file that belongs to somebody else; their mode stays.
            let _ = file.set_permissions(std::fs::Permissions::from_mode(0o600));
        }
        file.set_len(0)?;
    }
    file.write_all(bytes)
}

#[cfg(all(test, unix))]
mod private_file_tests {
    use super::write_private;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn an_export_is_readable_by_its_owner_alone() {
        let path = std::env::temp_dir().join(format!("pf-export-{}.toml", std::process::id()));
        let _ = std::fs::remove_file(&path);
        for (start, text) in [(None, "new file"), (Some("a longer older export"), "short")] {
            if let Some(old) = start {
                std::fs::write(&path, old).unwrap();
                std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
            }
            write_private(&path, text.as_bytes()).unwrap();
            assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        let _ = std::fs::remove_file(path);
    }
}
