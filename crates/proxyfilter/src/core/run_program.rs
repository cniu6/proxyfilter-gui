//! `proxyfilter run [--] <program> [args…]`: start a program whose TCP
//! connections the process injection engine routes. Linux only: on Windows the
//! engine loads itself into the programs that the rules name.

use crate::i18n::cli as tr;
use crate::problem::Problem;
use anyhow::Result;
use std::ffi::OsString;

/// `None` unless `args` is a `run` invocation. Looked at before anything else,
/// because every later argument belongs to the program.
pub(crate) fn run_command(args: &[OsString]) -> Option<Result<()>> {
    let (at, name) = super::cli::find_subcommand(args)?;
    if name != "run" {
        return None;
    }
    crate::i18n::activate(
        super::cli::explicit_language(&args[..at]).unwrap_or(proxyfilter_core::Language::System),
    );
    let mut command = &args[at + 1..];
    if command.first().is_some_and(|arg| arg == "--") {
        command = &command[1..];
    }
    Some(start(command))
}

fn start(command: &[OsString]) -> Result<()> {
    if command.is_empty() {
        return Err(Problem::new(tr::unknown_option, "PF1105").into());
    }
    #[cfg(target_os = "linux")]
    return proxyfilter_engine::redirect::run_preloaded(command).map_err(explain);
    #[cfg(not(target_os = "linux"))]
    Err(Problem::new(tr::run_linux_only, "PF4024").into())
}

/// The launcher's refusals in the user's language; system errors pass through.
#[cfg(target_os = "linux")]
fn explain(error: anyhow::Error) -> anyhow::Error {
    use proxyfilter_engine::redirect::RunRefusal;
    let Some(&refusal) = error.downcast_ref::<RunRefusal>() else {
        return error;
    };
    let (label, code): (fn() -> &'static str, _) = match refusal {
        RunRefusal::EngineNotRunning => (tr::run_not_running, "PF4018"),
        RunRefusal::NoLibrary => (tr::run_no_library, "PF4019"),
        RunRefusal::Static => (tr::run_static, "PF4020"),
        RunRefusal::OtherArch => (tr::run_other_arch, "PF4021"),
        RunRefusal::Privileged => (tr::run_privileged, "PF4022"),
        RunRefusal::Go => (tr::run_go, "PF4023"),
    };
    Problem::new(label, code).into()
}
