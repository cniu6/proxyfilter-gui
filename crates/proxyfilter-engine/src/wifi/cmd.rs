//! Bounded NetworkManager queries. Never treat truncated command output as an SSID.
use super::model::{UnavailableReason, MAX_OUTPUT_BYTES, QUERY_TIMEOUT};
use std::process::Command;
use std::time::Instant;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct CommandResult {
    pub success: bool,
    pub exit_code: Option<i32>,
    pub text: String,
    pub stderr: String,
}

pub(super) fn run(bin: &'static str, args: &[String]) -> Result<CommandResult, UnavailableReason> {
    run_until(bin, args, Instant::now() + QUERY_TIMEOUT)
}

/// Each adapter query shares the same absolute deadline for a given poll.
pub(super) fn run_until(
    bin: &'static str,
    args: &[String],
    deadline: Instant,
) -> Result<CommandResult, UnavailableReason> {
    let output = crate::unix_command::output(
        Command::new(bin)
            .args(args)
            .env("LC_ALL", "C.UTF-8")
            .env("NO_COLOR", "1"),
        &[],
        deadline,
        MAX_OUTPUT_BYTES,
    )
    .map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => UnavailableReason::ToolMissing,
        std::io::ErrorKind::PermissionDenied => UnavailableReason::AccessDenied,
        std::io::ErrorKind::TimedOut => UnavailableReason::Timeout,
        _ => UnavailableReason::InvalidOutput,
    })?;
    Ok(CommandResult {
        success: output.status.success(),
        exit_code: output.status.code(),
        text: String::from_utf8(output.stdout).map_err(|_| UnavailableReason::InvalidOutput)?,
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_truncated_profile_list_cannot_authorize_a_connection() {
        let result = super::run("printf", &["a".repeat(super::MAX_OUTPUT_BYTES + 1)]);
        assert_eq!(result.unwrap_err(), super::UnavailableReason::InvalidOutput);
    }

    #[test]
    fn captures_bounded_stderr_and_exit_code() {
        let result = super::run(
            "sh",
            &["-c".to_owned(), "printf 'err-text' >&2; exit 8".to_owned()],
        )
        .unwrap();
        assert!(!result.success);
        assert_eq!(result.exit_code, Some(8));
        assert_eq!(result.stderr, "err-text");
    }
}
