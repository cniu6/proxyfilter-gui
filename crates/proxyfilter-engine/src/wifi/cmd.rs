//! Bounded, shell-free subprocess helper for WLAN system tools (Linux `nmcli`,
//! macOS `networksetup`). Arguments are passed as a `Vec<String>` straight to
//! `exec`; no shell interprets them, so a network name can never inject a
//! command. Output is truncated and the child is killed at the deadline.

use super::model::{UnavailableReason, MAX_OUTPUT_BYTES, QUERY_TIMEOUT};
use std::io::Read;
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

/// Structured result of a bounded command: exit status plus truncated text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandResult {
    pub success: bool,
    pub text: String,
}

/// Run `bin` with explicit arguments, no shell, within [`QUERY_TIMEOUT`].
///
/// Both pipes are drained on helper threads so a chatty tool cannot deadlock,
/// and the child is killed if the deadline passes. Returns a stable reason on
/// spawn failure or timeout, never the raw OS error text.
pub(crate) fn run(bin: &'static str, args: &[String]) -> Result<CommandResult, UnavailableReason> {
    let deadline = Instant::now() + QUERY_TIMEOUT;
    run_until(bin, args, deadline)
}

/// Run with an explicit absolute deadline. Callers doing several sequential
/// commands (one per adapter) pass one shared deadline so the whole operation
/// stays bounded, not just each individual child.
pub(crate) fn run_until(
    bin: &'static str,
    args: &[String],
    deadline: Instant,
) -> Result<CommandResult, UnavailableReason> {
    if Instant::now() >= deadline {
        return Err(UnavailableReason::Timeout);
    }
    let mut child = Command::new(bin)
        .args(args)
        .env("LC_ALL", "C.UTF-8")
        .env("NO_COLOR", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|_| UnavailableReason::ToolMissing)?;

    let stdout = child.stdout.take().map(drain);
    let stderr = child.stderr.take().map(drain);
    let status = wait_until(&mut child, deadline)?;
    let out = stdout.and_then(|h| h.join().ok()).unwrap_or_default();
    let err = stderr.and_then(|h| h.join().ok()).unwrap_or_default();
    if !status {
        // A non-zero exit is a normal "not connected / not found" answer for
        // these tools; callers inspect `text` and decide. We still surface it.
        let mut text = out;
        if !text.is_empty() && !err.is_empty() {
            text.push('\n');
        }
        text.push_str(&err);
        return Ok(CommandResult {
            success: false,
            text,
        });
    }
    Ok(CommandResult {
        success: true,
        text: out,
    })
}

/// Spawn a thread that reads at most one byte past the cap from a pipe.
fn drain<R: Read + Send + 'static>(reader: R) -> thread::JoinHandle<String> {
    thread::spawn(move || {
        let mut buf = Vec::with_capacity(4096);
        let _ = reader
            .take(MAX_OUTPUT_BYTES as u64 + 1)
            .read_to_end(&mut buf);
        truncate(buf)
    })
}

/// Poll the child until it exits or `deadline` passes; kill on timeout.
/// Returns `false` for a non-zero exit, `true` for success.
fn wait_until(child: &mut Child, deadline: Instant) -> Result<bool, UnavailableReason> {
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Ok(status.success()),
            Ok(None) if Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(UnavailableReason::Timeout);
            }
            Ok(None) => thread::sleep(Duration::from_millis(25)),
            Err(_) => {
                let _ = child.kill();
                return Err(UnavailableReason::InvalidOutput);
            }
        }
    }
}

/// Keep only UTF-8-safe, bounded text; invalid bytes are replaced, never
/// propagated as raw command output to the UI.
fn truncate(mut bytes: Vec<u8>) -> String {
    if bytes.len() > MAX_OUTPUT_BYTES {
        bytes.truncate(MAX_OUTPUT_BYTES);
    }
    let mut text = String::from_utf8_lossy(&bytes).into_owned();
    if text.chars().count() > MAX_OUTPUT_BYTES {
        text = text.chars().take(MAX_OUTPUT_BYTES).collect();
    }
    text
}

#[cfg(test)]
mod tests {
    use super::truncate;

    #[test]
    fn truncates_and_replaces_invalid_utf8() {
        let mut bytes = vec![0xff, 0xfe];
        bytes.extend(std::iter::repeat_n(b'a', 20));
        let text = truncate(bytes);
        assert_eq!(text.chars().count(), 22);
        assert!(!text.contains('\0'));
    }
}
