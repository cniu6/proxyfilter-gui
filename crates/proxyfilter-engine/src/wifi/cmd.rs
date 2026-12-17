//! Bounded NetworkManager queries. Never treat truncated command output as an SSID.
use super::model::{UnavailableReason, MAX_OUTPUT_BYTES, QUERY_TIMEOUT};
use std::process::Command;
use std::time::Instant;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct CommandResult {
    pub success: bool,
    pub text: String,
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
        text: String::from_utf8(output.stdout).map_err(|_| UnavailableReason::InvalidOutput)?,
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_truncated_profile_list_cannot_authorize_a_connection() {
        let result = super::run("printf", &["a".repeat(super::MAX_OUTPUT_BYTES + 1)]);
        assert_eq!(result.unwrap_err(), super::UnavailableReason::InvalidOutput);
    }
}
