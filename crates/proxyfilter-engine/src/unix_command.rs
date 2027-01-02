//! Time and output limits for the Unix platform tools. No shell or inherited terminal.
use std::io::{self, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, ExitStatus, Output, Stdio};
use std::time::{Duration, Instant};

/// Resolve and invoke a privileged system tool strictly from fixed trusted
/// system directories without consulting the caller's `PATH`.
pub(crate) fn system_tool(
    name: &str,
    args: impl IntoIterator<Item = impl AsRef<std::ffi::OsStr>>,
    input: &[u8],
) -> io::Result<Output> {
    let path = crate::os_compat::find_system_tool(name).ok_or(io::ErrorKind::NotFound)?;
    output(
        Command::new(path).args(args).env(
            "LC_ALL",
            if cfg!(target_os = "macos") {
                "C"
            } else {
                "C.UTF-8"
            },
        ),
        input,
        Instant::now() + Duration::from_secs(8),
        1024 * 1024,
    )
}

fn nonblocking(fd: &impl AsRawFd) -> io::Result<()> {
    let fd = fd.as_raw_fd();
    // SAFETY: the caller owns the parent end of this pipe throughout both calls.
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
    if flags == -1 || unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) } == -1 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

fn drain(
    pipe: &mut Option<impl Read>,
    take: &mut dyn FnMut(&[u8]) -> io::Result<()>,
) -> io::Result<bool> {
    let Some(reader) = pipe else { return Ok(false) };
    let mut bytes = [0; 8192];
    match reader.read(&mut bytes) {
        Ok(0) => *pipe = None,
        Ok(n) => take(&bytes[..n])?,
        Err(err)
            if matches!(
                err.kind(),
                io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
            ) =>
        {
            return Ok(false)
        }
        Err(err) => return Err(err),
    }
    Ok(true)
}

/// One deadline covers stdin, both output pipes and process termination. A
/// descendant holding a pipe open cannot strand a thread in `wait_with_output`.
pub(crate) fn output(
    command: &mut Command,
    input: &[u8],
    deadline: Instant,
    limit: usize,
) -> io::Result<Output> {
    let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
    let keep = |buf: &mut Vec<u8>, bytes: &[u8]| {
        if bytes.len() > limit - buf.len() {
            return Err(io::ErrorKind::InvalidData.into());
        }
        buf.extend_from_slice(bytes);
        Ok(())
    };
    let status = drive(
        command,
        input,
        deadline,
        &mut |bytes| keep(&mut stdout, bytes),
        &mut |bytes| keep(&mut stderr, bytes),
    )?;
    Ok(Output {
        status,
        stdout,
        stderr,
    })
}

/// Like [`output`], handing both pipes to `sink` as they fill instead of
/// keeping them.
#[cfg(target_os = "linux")]
pub(crate) fn stream(
    command: &mut Command,
    deadline: Instant,
    sink: &mut dyn FnMut(&[u8]),
) -> io::Result<ExitStatus> {
    let sink = std::cell::RefCell::new(sink);
    let forward = |bytes: &[u8]| {
        (sink.borrow_mut())(bytes);
        Ok(())
    };
    drive(command, &[], deadline, &mut { forward }, &mut { forward })
}

fn drive(
    command: &mut Command,
    mut input: &[u8],
    deadline: Instant,
    on_stdout: &mut dyn FnMut(&[u8]) -> io::Result<()>,
    on_stderr: &mut dyn FnMut(&[u8]) -> io::Result<()>,
) -> io::Result<ExitStatus> {
    if Instant::now() >= deadline {
        return Err(io::ErrorKind::TimedOut.into());
    }
    let mut child = command
        .process_group(0)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let result = (|| {
        let writer = child.stdin.take().ok_or(io::ErrorKind::BrokenPipe)?;
        let mut out = child.stdout.take();
        let mut err = child.stderr.take();
        nonblocking(&writer)?;
        nonblocking(out.as_ref().ok_or(io::ErrorKind::BrokenPipe)?)?;
        nonblocking(err.as_ref().ok_or(io::ErrorKind::BrokenPipe)?)?;
        let mut stdin = (!input.is_empty()).then_some(writer);
        loop {
            if Instant::now() >= deadline {
                return Err(io::ErrorKind::TimedOut.into());
            }
            let mut progress = drain(&mut out, on_stdout)?;
            progress |= drain(&mut err, on_stderr)?;
            if let Some(pipe) = stdin.as_mut() {
                let mut broken = false;
                match pipe.write(input) {
                    Ok(0) if !input.is_empty() => return Err(io::ErrorKind::WriteZero.into()),
                    Ok(n) => {
                        input = &input[n..];
                        progress = true;
                    }
                    Err(e)
                        if matches!(
                            e.kind(),
                            io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
                        ) => {}
                    // Child exited early before draining stdin; close our pipe
                    // and continue draining stdout/stderr so we return the real exit status.
                    Err(e) if e.kind() == io::ErrorKind::BrokenPipe => {
                        broken = true;
                        progress = true;
                    }
                    Err(e) => return Err(e),
                }
                if input.is_empty() || broken {
                    stdin = None;
                }
            }
            if out.is_none() && err.is_none() {
                if let Some(status) = child.try_wait()? {
                    return Ok(status);
                }
            }
            if !progress {
                std::thread::sleep(Duration::from_millis(5));
            }
        }
    })();
    if result.is_err() {
        terminate_child(&mut child);
    }
    result
}

/// Kill the child's entire process group on timeout or error. If killing
/// fails with `EPERM` (for example a non-root caller timing out a setuid-root
/// `pkexec`), poll `try_wait` briefly instead of blocking forever in `wait()`.
fn terminate_child(child: &mut Child) {
    let mut eperm = false;
    if let Ok(pgid) = i32::try_from(child.id()) {
        if pgid > 0 {
            // SAFETY: `child` was spawned with `process_group(0)` and has not
            // been reaped yet, so its PID/PGID cannot have been recycled.
            let rc = unsafe { libc::kill(-pgid, libc::SIGKILL) };
            if rc != 0 && io::Error::last_os_error().raw_os_error() == Some(libc::EPERM) {
                eperm = true;
            }
        }
    }
    if let Err(err) = child.kill() {
        if err.raw_os_error() == Some(libc::EPERM) {
            eperm = true;
        }
    }
    if eperm {
        let wait_until = Instant::now() + Duration::from_millis(500);
        while Instant::now() < wait_until {
            match child.try_wait() {
                Ok(Some(_)) | Err(_) => return,
                Ok(None) => std::thread::sleep(Duration::from_millis(10)),
            }
        }
    } else {
        let _ = child.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_duplex_pipes_can_exceed_kernel_pipe_capacity() {
        let input = vec![b'x'; 256 * 1024];
        let out = output(
            Command::new("tr").args(["x", "y"]),
            &input,
            Instant::now() + Duration::from_secs(10),
            input.len(),
        )
        .unwrap();
        assert!(out.status.success());
        assert_eq!(out.stdout, vec![b'y'; input.len()]);
    }

    #[test]
    fn oversized_output_is_never_a_partial_success() {
        let result = output(
            Command::new("printf").arg("12345"),
            b"",
            Instant::now() + Duration::from_secs(3),
            4,
        );
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::InvalidData);
    }

    #[test]
    fn expiry_stops_the_child_and_an_expired_budget_skips_spawn() {
        let result = output(
            Command::new("sleep").arg("5"),
            b"",
            Instant::now() + Duration::from_millis(50),
            32,
        );
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::TimedOut);
        let result = output(
            &mut Command::new("nonexistent-pf-test"),
            b"",
            Instant::now(),
            32,
        );
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::TimedOut);
    }

    #[test]
    fn early_child_exit_preserves_stderr_and_exit_status_on_broken_pipe() {
        let large_input = vec![b'a'; 256 * 1024];
        let out = output(
            Command::new("sh").args(["-c", "echo real-error >&2; exit 42"]),
            &large_input,
            Instant::now() + Duration::from_secs(5),
            4096,
        )
        .expect("early child exit must return exit status and stderr rather than BrokenPipe");
        assert_eq!(out.status.code(), Some(42));
        assert_eq!(String::from_utf8_lossy(&out.stderr).trim(), "real-error");
    }

    #[test]
    fn timeout_kills_entire_process_group_including_grandchildren() {
        let dir = tempfile::tempdir().unwrap();
        let pid_file = dir.path().join("grandchild.pid");
        let script = format!("sleep 30 & echo $! > '{}'; wait", pid_file.display());
        let result = output(
            Command::new("/bin/sh").args(["-c", &script]),
            b"",
            Instant::now() + Duration::from_millis(200),
            4096,
        );
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::TimedOut);
        if let Ok(text) = std::fs::read_to_string(&pid_file) {
            if let Ok(pid) = text.trim().parse::<libc::pid_t>() {
                // Give the kernel a brief moment to clean up the killed grandchild.
                let mut alive = true;
                for _ in 0..20 {
                    // SAFETY: signal 0 only probes process existence.
                    if unsafe { libc::kill(pid, 0) } != 0
                        && io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH)
                    {
                        alive = false;
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
                assert!(!alive, "grandchild {pid} must be killed with process group");
            }
        }
    }
}
