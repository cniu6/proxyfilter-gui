//! Passphrase acquisition for headless CLI and `--service` runs.
//!
//! Passphrases are NEVER accepted as command-line arguments. Automated and
//! service deployments supply a file path via `PROXYFILTER_PASSPHRASE_FILE`;
//! interactive headless terminals prompt on stdin with echo suppressed.

use anyhow::{anyhow, Result};
use proxyfilter_core::{CryptoError, MAX_PASSPHRASE_BYTES};
use std::io::{self, IsTerminal, Read, Write};
use std::path::Path;
use zeroize::Zeroizing;

/// Environment variable naming a regular file whose contents hold the passphrase.
pub(crate) use super::shared::PASSPHRASE_FILE_ENV;

/// Returns the path configured in `PROXYFILTER_PASSPHRASE_FILE`, if non-empty.
pub(crate) fn env_passphrase_file() -> Option<std::ffi::OsString> {
    std::env::var_os(PASSPHRASE_FILE_ENV).filter(|v| !v.is_empty())
}

/// Read a single passphrase from `path` (regular file only, bounded read,
/// strips at most one trailing `\r\n` or `\n`).
pub(crate) fn read_passphrase_file(path: &Path) -> Result<Zeroizing<String>> {
    #[cfg(unix)]
    let file = {
        use std::os::unix::fs::OpenOptionsExt;
        std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path)
            .map_err(|_| anyhow!(CryptoError::PassphraseFile))?
    };
    #[cfg(not(unix))]
    let file = {
        let meta = path
            .symlink_metadata()
            .map_err(|_| anyhow!(CryptoError::PassphraseFile))?;
        if !meta.is_file() {
            return Err(anyhow!(CryptoError::PassphraseFile));
        }
        std::fs::File::open(path).map_err(|_| anyhow!(CryptoError::PassphraseFile))?
    };
    let meta = file
        .metadata()
        .map_err(|_| anyhow!(CryptoError::PassphraseFile))?;
    if !meta.is_file() {
        return Err(anyhow!(CryptoError::PassphraseFile));
    }
    let mut raw = Zeroizing::new(Vec::new());
    file.take((MAX_PASSPHRASE_BYTES + 3) as u64)
        .read_to_end(&mut raw)
        .map_err(|_| anyhow!(CryptoError::PassphraseFile))?;
    let valid = std::str::from_utf8(&raw).map_err(|_| anyhow!(CryptoError::PassphraseFile))?;
    let text = Zeroizing::new(valid.to_owned());
    drop(raw);
    normalize_passphrase(text, CryptoError::PassphraseFile)
}

fn normalize_passphrase(
    mut value: Zeroizing<String>,
    err: CryptoError,
) -> Result<Zeroizing<String>> {
    if value.ends_with('\n') {
        value.pop();
        if value.ends_with('\r') {
            value.pop();
        }
    }
    if value.is_empty() || value.len() > MAX_PASSPHRASE_BYTES {
        return Err(anyhow!(err));
    }
    Ok(value)
}

/// Acquire a passphrase according to the execution mode:
/// - `--service`: strictly requires `PROXYFILTER_PASSPHRASE_FILE` (`PF1048`).
/// - `--headless`: uses `PROXYFILTER_PASSPHRASE_FILE` if set, else prompts stdin
///   if stdin is a TTY, else fails with `PF1040`.
pub(crate) fn resolve_cli_passphrase(service: bool) -> Result<Zeroizing<String>> {
    if let Some(path) = env_passphrase_file() {
        return read_passphrase_file(Path::new(&path));
    }
    if service {
        return Err(anyhow!(CryptoError::ServiceNeedsPassphraseFile));
    }
    if io::stdin().is_terminal() {
        return prompt_tty_passphrase();
    }
    Err(anyhow!(CryptoError::Locked))
}

/// Write `prompt` to standard error and read one line without echoing it,
/// without its line ending.
pub(crate) fn read_hidden_line(prompt: &str) -> io::Result<Zeroizing<String>> {
    let mut stderr = io::stderr();
    let _ = stderr.write_all(prompt.as_bytes());
    let _ = stderr.flush();
    let _echo_guard = EchoGuard::disable();
    let mut line = Zeroizing::new(String::new());
    io::stdin().read_line(&mut line)?;
    let _ = stderr.write_all(b"\n");
    let _ = stderr.flush();
    while line.ends_with(['\r', '\n']) {
        line.pop();
    }
    Ok(line)
}

fn prompt_tty_passphrase() -> Result<Zeroizing<String>> {
    let line = read_hidden_line(crate::i18n::encryption::cli_prompt_passphrase())
        .map_err(|_| anyhow!(CryptoError::Locked))?;
    normalize_passphrase(line, CryptoError::InvalidPassphrase)
}

#[cfg(windows)]
struct EchoGuard {
    handle: windows_sys::Win32::Foundation::HANDLE,
    original_mode: u32,
}

#[cfg(windows)]
impl EchoGuard {
    fn disable() -> Option<Self> {
        use windows_sys::Win32::System::Console::{
            GetConsoleMode, GetStdHandle, SetConsoleMode, ENABLE_ECHO_INPUT, STD_INPUT_HANDLE,
        };
        // SAFETY: standard Win32 console handle queries on the process's stdin.
        unsafe {
            let handle = GetStdHandle(STD_INPUT_HANDLE);
            if handle.is_null() || handle == windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE {
                return None;
            }
            let mut mode = 0u32;
            if GetConsoleMode(handle, &mut mode) == 0 {
                return None;
            }
            if SetConsoleMode(handle, mode & !ENABLE_ECHO_INPUT) == 0 {
                return None;
            }
            Some(Self {
                handle,
                original_mode: mode,
            })
        }
    }
}

#[cfg(windows)]
impl Drop for EchoGuard {
    fn drop(&mut self) {
        // SAFETY: restores the mode saved immediately before clearing ENABLE_ECHO_INPUT.
        unsafe {
            windows_sys::Win32::System::Console::SetConsoleMode(self.handle, self.original_mode);
        }
    }
}

#[cfg(unix)]
struct EchoGuard {
    fd: std::os::unix::io::RawFd,
    original: libc::termios,
}

#[cfg(unix)]
impl EchoGuard {
    fn disable() -> Option<Self> {
        use std::os::unix::io::AsRawFd;
        let fd = io::stdin().as_raw_fd();
        // SAFETY: termios initialized by `tcgetattr` before reading or mutating.
        unsafe {
            let mut termios = std::mem::zeroed::<libc::termios>();
            if libc::tcgetattr(fd, &mut termios) != 0 {
                return None;
            }
            let original = termios;
            termios.c_lflag &= !libc::ECHO;
            if libc::tcsetattr(fd, libc::TCSANOW, &termios) != 0 {
                return None;
            }
            Some(Self { fd, original })
        }
    }
}

#[cfg(unix)]
impl Drop for EchoGuard {
    fn drop(&mut self) {
        // SAFETY: restores the exact termios state saved before clearing ECHO.
        unsafe {
            libc::tcsetattr(self.fd, libc::TCSANOW, &self.original);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::problem::Problem;

    #[test]
    fn passphrase_file_reads_valid_strips_one_newline_and_rejects_bad_inputs() {
        let dir = tempfile::tempdir().unwrap();
        let ok_file = dir.path().join("pass.txt");
        std::fs::write(&ok_file, "my-secret-pw\r\n").unwrap();
        assert_eq!(
            read_passphrase_file(&ok_file).unwrap().as_str(),
            "my-secret-pw"
        );

        // Internal spaces are preserved verbatim.
        std::fs::write(&ok_file, "  pass phrase \n").unwrap();
        assert_eq!(
            read_passphrase_file(&ok_file).unwrap().as_str(),
            "  pass phrase "
        );

        // Empty file rejected with PF1046.
        let empty_file = dir.path().join("empty.txt");
        std::fs::write(&empty_file, "\n").unwrap();
        assert_eq!(
            Problem::from_error(&read_passphrase_file(&empty_file).unwrap_err()).code(),
            "PF1046"
        );

        // Missing file rejected with PF1046.
        let missing = dir.path().join("missing.txt");
        assert_eq!(
            Problem::from_error(&read_passphrase_file(&missing).unwrap_err()).code(),
            "PF1046"
        );

        // Directory rejected with PF1046.
        assert_eq!(
            Problem::from_error(&read_passphrase_file(dir.path()).unwrap_err()).code(),
            "PF1046"
        );

        // Oversized file rejected with PF1046.
        let huge = dir.path().join("huge.txt");
        std::fs::write(&huge, vec![b'a'; MAX_PASSPHRASE_BYTES + 1]).unwrap();
        assert_eq!(
            Problem::from_error(&read_passphrase_file(&huge).unwrap_err()).code(),
            "PF1046"
        );

        // Invalid UTF-8 rejected with PF1046.
        let bad_utf8 = dir.path().join("bad.txt");
        std::fs::write(&bad_utf8, [0xff, 0xfe]).unwrap();
        assert_eq!(
            Problem::from_error(&read_passphrase_file(&bad_utf8).unwrap_err()).code(),
            "PF1046"
        );
    }

    #[test]
    fn service_error_code_matches_all_locales() {
        use crate::i18n::{with_locale, Locale};
        let err = anyhow!(CryptoError::ServiceNeedsPassphraseFile);
        let problem = Problem::from_error(&err);
        assert_eq!(problem.code(), "PF1048");
        for locale in Locale::ALL {
            with_locale(locale, || {
                let text = problem.to_string();
                assert!(text.contains(PASSPHRASE_FILE_ENV), "{locale:?}: {text}");
            });
        }
    }
}
