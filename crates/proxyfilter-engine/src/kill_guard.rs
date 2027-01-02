//! Undo Unix network setup when this process dies without stopping.
//!
//! A killed process cannot run its undo list. Redirect rules (nftables/pf),
//! eBPF slot routes, and TUN policy/`-ifscope` routes would stay behind until
//! the next start. [`Guard`] keeps a small `sh` child waiting on a pipe. A
//! normal stop tells it to exit; if the pipe closes without that word
//! (`SIGKILL`, abort, crash), the child runs the same undo commands the engine
//! would have run.

use std::io::Write;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};

/// The word a normal stop writes before it undoes the rules itself.
const STOP: &str = "stop";

pub(crate) struct Guard {
    child: Child,
    stdin: Option<ChildStdin>,
}

impl Guard {
    /// Start the watcher for `commands` (absolute program path, arguments),
    /// run in order on an unexpected exit. `None` when `sh` cannot start; the
    /// rules then work as before and the next start reclaims any leftovers.
    pub(crate) fn arm(commands: &[(&Path, Vec<String>)]) -> Option<Self> {
        let sh = crate::os_compat::find_in_path("sh").or_else(|| {
            Path::new("/bin/sh")
                .is_file()
                .then(|| PathBuf::from("/bin/sh"))
        })?;
        let mut child = Command::new(sh)
            .arg("-c")
            .arg(script(commands))
            .env("LC_ALL", "C")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            // Its own process group: a Ctrl+C or a group kill aimed at this
            // process must not take the watcher down with it.
            .process_group(0)
            .spawn()
            .ok()?;
        let stdin = child.stdin.take();
        Some(Self { child, stdin })
    }

    /// Tell the watcher this is a normal stop and wait for it to exit, so it
    /// can never undo the rules of a later start.
    pub(crate) fn disarm(mut self) {
        self.finish();
    }

    fn finish(&mut self) {
        if let Some(mut stdin) = self.stdin.take() {
            let _ = writeln!(stdin, "{STOP}");
        }
        let _ = self.child.wait();
    }
}

impl Drop for Guard {
    fn drop(&mut self) {
        self.finish();
    }
}

/// `sh` program: ignore terminal signals, wait for one line, and run the
/// undo commands unless that line is the stop word.
fn script(commands: &[(&Path, Vec<String>)]) -> String {
    let mut out =
        format!("trap '' INT HUP TERM PIPE\nIFS= read -r line\n[ \"$line\" = {STOP} ] && exit 0\n");
    for (bin, args) in commands {
        out.push_str(&quote(&bin.to_string_lossy()));
        for arg in args {
            out.push(' ');
            out.push_str(&quote(arg));
        }
        out.push('\n');
    }
    out
}

/// Single-quote one word for `sh`.
fn quote(word: &str) -> String {
    format!("'{}'", word.replace('\'', r"'\''"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn touch(path: &Path) -> Vec<(&'static Path, Vec<String>)> {
        vec![(
            Path::new("/usr/bin/touch"),
            vec![path.to_string_lossy().into_owned()],
        )]
    }

    fn wait_for(path: &Path) -> bool {
        let end = Instant::now() + Duration::from_secs(5);
        while Instant::now() < end {
            if path.exists() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        false
    }

    #[test]
    fn a_closed_pipe_without_the_stop_word_runs_the_undo_commands() {
        let dir = tempfile::tempdir().unwrap();
        let marker = dir.path().join("it's undone");
        let commands = touch(&marker);
        let mut guard = Guard::arm(&commands).unwrap();
        // What the kernel does when this process is killed: the pipe closes.
        drop(guard.stdin.take());
        assert!(wait_for(&marker), "undo commands did not run");
        let _ = guard.child.wait();
    }

    #[test]
    fn a_normal_stop_never_runs_the_undo_commands() {
        let dir = tempfile::tempdir().unwrap();
        let marker = dir.path().join("undone");
        let commands = touch(&marker);
        Guard::arm(&commands).unwrap().disarm();
        std::thread::sleep(Duration::from_millis(100));
        assert!(!marker.exists());
    }

    #[test]
    fn words_are_quoted_for_sh() {
        assert_eq!(quote("a b"), "'a b'");
        assert_eq!(quote("it's"), r"'it'\''s'");
    }
}
