//! Show a file in the system's file manager with the file itself selected.
use std::io;
use std::path::Path;

/// Open the folder of `path` with the file selected. Blocks for a moment on
/// Linux while the file manager answers; call it from a background task.
pub(crate) fn reveal_file(path: &Path) -> io::Result<()> {
    // A program may have been removed or updated since it was listed.
    path.metadata()?;
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // Explorer parses its own command line: the quotes belong after the
        // comma. A Windows path cannot contain a quote.
        if path.as_os_str().as_encoded_bytes().contains(&b'"') {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        std::process::Command::new(super::windows_explorer_path())
            .raw_arg(format!("/select,\"{}\"", path.display()))
            .spawn()
            .map(|_| ())
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("/usr/bin/open")
            .arg("-R")
            .arg(path)
            .spawn()
            .map(super::reap_child)
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        #[cfg(all(feature = "desktop", target_os = "linux"))]
        if show_items(path) {
            return Ok(());
        }
        super::open_folder(path.parent().unwrap_or(path))
    }
}

/// The freedesktop file manager interface that Nautilus, Dolphin, Nemo,
/// Thunar and others provide. Without one, the folder is opened instead.
#[cfg(all(feature = "desktop", target_os = "linux"))]
fn show_items(path: &Path) -> bool {
    zbus::blocking::Connection::session()
        .and_then(|bus| {
            bus.call_method(
                Some("org.freedesktop.FileManager1"),
                "/org/freedesktop/FileManager1",
                Some("org.freedesktop.FileManager1"),
                "ShowItems",
                &([file_uri(path)].as_slice(), ""),
            )
        })
        .is_ok()
}

#[cfg_attr(not(all(feature = "desktop", target_os = "linux")), allow(dead_code))]
fn file_uri(path: &Path) -> String {
    let mut uri = String::from("file://");
    for byte in path.as_os_str().as_encoded_bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'/' | b'-' | b'.' | b'_' | b'~' => {
                uri.push(char::from(*byte));
            }
            _ => uri.push_str(&format!("%{byte:02X}")),
        }
    }
    uri
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_uris_escape_everything_special() {
        assert_eq!(
            file_uri(Path::new("/opt/My App/100%/é")),
            "file:///opt/My%20App/100%25/%C3%A9"
        );
    }

    #[test]
    fn a_missing_file_is_reported_instead_of_opening_something_else() {
        let gone = std::env::temp_dir().join("proxyfilter-no-such-program");
        assert!(reveal_file(&gone).is_err());
    }
}
