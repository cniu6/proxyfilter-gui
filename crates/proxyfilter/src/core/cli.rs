//! Only an unambiguous, explicitly named directory may influence help and error language.

use crate::{i18n::cli as tr, problem::Problem};
use anyhow::{bail, ensure, Context, Result};
use proxyfilter_core::{Language, PersistenceStore};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::Duration;

const NEED_DIR: Problem = Problem::new(tr::missing_dir, "PF1102");

fn split_data_dir_eq(arg: &OsString) -> Option<&str> {
    arg.to_str()?.strip_prefix("--data-dir=")
}

/// Read only preferences. No default location, lock, journal or profile is opened here.
pub(crate) fn explicit_language(args: &[OsString]) -> Option<Language> {
    let mut found: Option<PathBuf> = None;
    let mut i = 0;
    while i < args.len() {
        if args[i] == "--data-dir" {
            if found.is_some() {
                return None;
            }
            let path = args.get(i + 1)?;
            if path.is_empty() || path.to_string_lossy().starts_with('-') {
                return None;
            }
            found = Some(PathBuf::from(path));
            i += 2;
        } else if let Some(val) = split_data_dir_eq(&args[i]) {
            if found.is_some() || val.is_empty() || val.starts_with('-') {
                return None;
            }
            found = Some(PathBuf::from(val));
            i += 1;
        } else {
            i += 1;
        }
    }
    let path = found?;
    let (prefs, _) = PersistenceStore::new(&path)
        .load_preferences_with_warning()
        .ok()?;
    Some(prefs.language)
}

/// Parsed options; a build without desktop support always runs headlessly.
pub(crate) struct Options {
    pub(crate) data_dir: PathBuf,
    pub(crate) headless: bool,
    /// Start the window minimized (used by sign-in autostart).
    #[cfg_attr(not(feature = "console"), allow(dead_code))]
    pub(crate) minimized: bool,
    /// Run as a Windows Service Control Manager process.
    pub(crate) service: bool,
    /// Nonce written back after an elevated UAC launch verifies its admin token.
    pub(crate) elevated_verify: Option<String>,
    /// Target engine or service action to automatically activate after elevation.
    #[cfg_attr(not(feature = "console"), allow(dead_code))]
    pub(crate) auto_activate: Option<crate::elevation::ElevationTarget>,
    /// The process this one replaces after an update; it is waited for.
    #[cfg_attr(not(feature = "desktop"), allow(dead_code))]
    pub(crate) after_update: Option<u32>,
    pub(crate) run_for: Option<Duration>,
    /// Query a running background instance over its control channel and exit.
    pub(crate) ipc_status: bool,
    data_dir_given: bool,
}

impl Options {
    /// Moves data from where older builds kept it into the default data
    /// directory. Runs only for a real launch without `--data-dir`, so parsing
    /// (and the tests that parse) never touch a profile.
    pub(crate) fn settle_data_dir(&mut self) {
        if !self.data_dir_given {
            self.data_dir = settled_data_dir();
        }
    }
}

/// Read-only commands return before constructing a profile or starting the runtime.
pub(crate) enum Invocation {
    Help,
    Version,
    Run(Options),
    Command(crate::core::cli_cmd::CliCommand),
}

/// True when `args` asks for console output (legacy CLI flags or any subcommand),
/// so Windows GUI release builds attach to the parent console.
#[cfg_attr(
    not(all(windows, feature = "console", not(debug_assertions))),
    allow(dead_code)
)]
pub(crate) fn is_console_invocation(args: &[OsString]) -> bool {
    if args.iter().any(|arg| {
        matches!(
            arg.to_str(),
            Some(
                "--headless"
                    | "--ipc-status"
                    | "--strict-status"
                    | "--strict-off"
                    | "--help"
                    | "-h"
                    | "--version"
                    | "-V"
            )
        )
    }) {
        return true;
    }
    find_subcommand(args).is_some()
}

/// True when `args` targets one of the built-in CLI subcommands (skipping value-taking global flags).
pub(crate) fn is_subcommand_invocation(args: &[OsString]) -> bool {
    find_subcommand(args).is_some()
}

/// Locate the first positional token (skipping value-taking global flags) if it
/// names a built-in CLI subcommand.
pub(crate) fn find_subcommand(args: &[OsString]) -> Option<(usize, String)> {
    let mut i = 0;
    while i < args.len() {
        let token = args[i].to_str()?;
        match token {
            "--data-dir" | "--elevated-verify" | "--auto-activate" | "--after-update"
            | "--run-for" => {
                i += 2;
                continue;
            }
            eq if eq.starts_with("--data-dir=") => {
                i += 1;
                continue;
            }
            "--headless" | "--minimized" | "--service" | "--ipc-status" => {
                i += 1;
                continue;
            }
            "-h" | "--help" | "-V" | "--version" => return None,
            other if other.starts_with('-') => return None,
            other => {
                return crate::core::cli_cmd::SUBCOMMANDS
                    .contains(&other)
                    .then(|| (i, other.to_owned()));
            }
        }
    }
    None
}

impl Options {
    /// Never substitute the user's real profile on malformed input.
    pub(crate) fn parse(args: impl IntoIterator<Item = OsString>) -> Result<Invocation> {
        let raw: Vec<OsString> = args.into_iter().collect();
        if let Some((sub_idx, sub_name)) = find_subcommand(&raw) {
            let mut data_dir = None;
            let mut before = raw[..sub_idx].iter().cloned();
            while let Some(flag) = before.next() {
                match flag.to_str() {
                    Some("--data-dir") => {
                        ensure!(
                            data_dir.is_none(),
                            Problem::new(tr::duplicate_dir, "PF1101")
                        );
                        let path = before.next().context(NEED_DIR)?;
                        ensure!(
                            !path.is_empty() && !path.to_string_lossy().starts_with('-'),
                            NEED_DIR
                        );
                        data_dir = Some(PathBuf::from(path));
                    }
                    Some(eq) if eq.starts_with("--data-dir=") => {
                        ensure!(
                            data_dir.is_none(),
                            Problem::new(tr::duplicate_dir, "PF1101")
                        );
                        let val = &eq["--data-dir=".len()..];
                        ensure!(!val.is_empty() && !val.starts_with('-'), NEED_DIR);
                        data_dir = Some(PathBuf::from(val));
                    }
                    _ => bail!(Problem::new(tr::unknown_option, "PF1105")),
                }
            }
            let rest = raw[sub_idx + 1..].to_vec();
            let cmd = crate::core::cli_cmd::parse_command(&sub_name, rest, data_dir)?;
            return Ok(Invocation::Command(cmd));
        }
        let mut args = raw.into_iter();
        let mut data_dir = None;
        let mut headless = !cfg!(feature = "console");
        let mut minimized = false;
        let mut service = false;
        let mut elevated_verify = None;
        let mut auto_activate = None;
        let mut after_update = None;
        let mut run_for = None;
        let mut ipc_status = false;
        while let Some(flag) = args.next() {
            match flag.to_str() {
                Some("-h" | "--help") => return Ok(Invocation::Help),
                Some("-V" | "--version") => return Ok(Invocation::Version),
                Some("--headless") => headless = true,
                Some("--minimized") => minimized = true,
                Some("--ipc-status") => ipc_status = true,
                Some("--service") => {
                    headless = true;
                    service = true;
                }
                Some("--elevated-verify") => {
                    let nonce = args
                        .next()
                        .and_then(|s| s.into_string().ok())
                        .filter(|s| crate::elevation::is_valid_nonce(s))
                        .context(Problem::new(tr::unknown_option, "PF1105"))?;
                    elevated_verify = Some(nonce);
                }
                Some("--auto-activate") => {
                    let target = args
                        .next()
                        .and_then(|s| s.into_string().ok())
                        .and_then(|s| crate::elevation::ElevationTarget::from_token(&s))
                        .context(Problem::new(tr::unknown_option, "PF1105"))?;
                    auto_activate = Some(target);
                }
                Some("--after-update") => {
                    after_update = Some(
                        args.next()
                            .and_then(|n| n.to_str()?.parse::<u32>().ok())
                            .context(Problem::new(tr::unknown_option, "PF1105"))?,
                    );
                }
                Some("--data-dir") => {
                    ensure!(
                        data_dir.is_none(),
                        Problem::new(tr::duplicate_dir, "PF1101")
                    );
                    let path = args.next().context(NEED_DIR)?;
                    ensure!(
                        !path.is_empty() && !path.to_string_lossy().starts_with('-'),
                        NEED_DIR
                    );
                    data_dir = Some(PathBuf::from(path));
                }
                Some(eq) if eq.starts_with("--data-dir=") => {
                    ensure!(
                        data_dir.is_none(),
                        Problem::new(tr::duplicate_dir, "PF1101")
                    );
                    let val = &eq["--data-dir=".len()..];
                    ensure!(!val.is_empty() && !val.starts_with('-'), NEED_DIR);
                    data_dir = Some(PathBuf::from(val));
                }
                Some("--run-for") => {
                    ensure!(
                        run_for.is_none(),
                        Problem::new(tr::duplicate_duration, "PF1103")
                    );
                    let secs = args
                        .next()
                        .and_then(|n| n.to_str()?.parse::<u64>().ok())
                        .filter(|n| (1..=86_400).contains(n))
                        .context(Problem::new(tr::invalid_duration, "PF1104"))?;
                    run_for = Some(Duration::from_secs(secs));
                }
                _ => bail!(Problem::new(tr::unknown_option, "PF1105")),
            }
        }
        ensure!(
            headless || run_for.is_none(),
            Problem::new(tr::headless_required, "PF1106")
        );
        ensure!(
            !service || run_for.is_none(),
            Problem::new(tr::service_no_duration, "PF1108")
        );
        ensure!(
            !ipc_status
                || !(service
                    || run_for.is_some()
                    || elevated_verify.is_some()
                    || auto_activate.is_some()
                    || minimized),
            Problem::new(tr::unknown_option, "PF1105")
        );
        Ok(Invocation::Run(Self {
            data_dir_given: data_dir.is_some(),
            data_dir: data_dir.unwrap_or_else(default_data_dir),
            headless,
            minimized,
            service,
            elevated_verify,
            auto_activate,
            after_update,
            run_for,
            ipc_status,
        }))
    }
}

/// The per-user data directory. Installed and portable builds use the same
/// one, so settings never land next to the executable:
/// `%LOCALAPPDATA%\ProxyFilterGUI` on Windows, `~/Library/Application
/// Support/ProxyFilterGUI` on macOS, and the XDG data directory
/// (`~/.local/share/proxyfiltergui`) on Linux.
pub(crate) fn default_data_dir() -> PathBuf {
    #[cfg(target_os = "linux")]
    {
        if let Some(base) = std::env::var_os("XDG_DATA_HOME")
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
        {
            return base.join("proxyfiltergui");
        }
        home_dir().join(".local/share/proxyfiltergui")
    }
    #[cfg(target_os = "macos")]
    {
        home_dir().join("Library/Application Support/ProxyFilterGUI")
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        std::env::var_os("LOCALAPPDATA")
            .or_else(|| std::env::var_os("HOME"))
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."))
            .join("ProxyFilterGUI")
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn home_dir() -> PathBuf {
    std::env::var_os("HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

/// Read-only data directory lookup for CLI subcommands: honors an unmigrated
/// legacy folder on Linux/macOS without moving anything on disk.
pub(crate) fn existing_data_dir() -> PathBuf {
    let target = default_data_dir();
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    {
        let legacy = home_dir().join("ProxyFilterGUI");
        if !target.exists() && legacy.is_dir() && legacy != target {
            return legacy;
        }
    }
    target
}

/// The default data directory, after moving data that older builds kept in
/// `~/ProxyFilterGUI` on Linux and macOS.
fn settled_data_dir() -> PathBuf {
    let target = default_data_dir();
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    {
        settle_legacy_dir(&home_dir().join("ProxyFilterGUI"), target)
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        target
    }
}

/// Moves `legacy` to `target` when only the legacy directory exists. Keeps
/// using `legacy` when another instance still holds it or the move fails, so
/// no settings are lost or split between two places.
#[cfg_attr(not(any(target_os = "linux", target_os = "macos")), allow(dead_code))]
fn settle_legacy_dir(legacy: &Path, target: PathBuf) -> PathBuf {
    if target.exists() || !legacy.is_dir() || legacy == target {
        return target;
    }
    let _migration_guard = target.parent().and_then(|parent| {
        std::fs::create_dir_all(parent).ok()?;
        let guard_path = parent.join(".proxyfilter-migrate.lock");
        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(guard_path)
            .ok()?;
        file.try_lock().ok()?;
        Some(file)
    });
    if _migration_guard.is_none() {
        return legacy.to_path_buf();
    }
    if target.exists() {
        return target;
    }
    let lock = legacy.join(".proxyfilter.lock");
    let _legacy_guard: Option<std::fs::File> = if lock.exists() {
        let Ok(file) = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&lock)
        else {
            return legacy.to_path_buf();
        };
        if file.try_lock().is_err() {
            return legacy.to_path_buf();
        }
        // Keep the flock held across rename on Unix; Windows refuses to rename
        // a directory containing an open handle so release it before rename there.
        #[cfg(unix)]
        {
            Some(file)
        }
        #[cfg(not(unix))]
        {
            drop(file);
            None
        }
    } else {
        None
    };
    if std::fs::rename(legacy, &target).is_ok() {
        target
    } else {
        legacy.to_path_buf()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<Option<Options>> {
        Ok(match Options::parse(args.iter().map(OsString::from))? {
            Invocation::Run(opts) => Some(opts),
            Invocation::Help | Invocation::Version | Invocation::Command(_) => None,
        })
    }

    #[test]
    fn explicit_storage_and_bounded_headless_runtime() {
        let args = ["--data-dir", "代理 1", "--run-for", "2", "--headless"];
        let opts = parse(&args).unwrap().unwrap();
        assert!(opts.headless);
        assert_eq!(opts.data_dir, PathBuf::from("代理 1"));
        assert_eq!(opts.run_for, Some(Duration::from_secs(2)));
        assert!(parse(&["--help"]).unwrap().is_none());
    }

    #[test]
    fn minimized_is_a_plain_flag_that_defaults_off() {
        assert!(!parse(&[]).unwrap().unwrap().minimized);
        assert!(parse(&["--minimized"]).unwrap().unwrap().minimized);
        let both = parse(&["--minimized", "--data-dir", "x"]).unwrap().unwrap();
        assert!(both.minimized);
        assert_eq!(both.data_dir, PathBuf::from("x"));
        let svc = parse(&["--service"]).unwrap().unwrap();
        assert!(svc.service && svc.headless);
        assert!(parse(&["--service", "--run-for", "5"]).is_err());
    }

    #[test]
    fn help_and_argument_errors_use_only_an_explicit_read_only_preference() {
        use crate::i18n::{self, Locale};
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("preferences.toml");
        let mut args = vec![
            OsString::from("--help"),
            OsString::from("--data-dir"),
            dir.path().into(),
        ];
        assert_eq!(explicit_language(&args), Some(Language::System));
        assert_eq!(dir.path().read_dir().unwrap().count(), 0);
        std::fs::write(&path, "language = 'en'").unwrap();
        assert_eq!(explicit_language(&args), Some(Language::En));
        assert_eq!(dir.path().read_dir().unwrap().count(), 1);
        args.push("--data-dir".into());
        assert_eq!(explicit_language(&args), None);
        let error = parse(&["--private-token"]).err().unwrap();
        let issue = Problem::from_error(&error);
        assert_eq!(issue.code(), "PF1105");
        assert!(!issue.text().contains("private-token"));
        i18n::with_locale(Locale::En, || {
            assert!(issue.text().contains("Unknown option"));
            assert!(tr::help().contains("without a window"));
        });
        i18n::with_locale(Locale::Zh, || {
            assert!(issue.text().contains("未知参数"));
            assert!(tr::help().contains("无窗口运行"));
        });
    }

    #[test]
    fn help_names_the_bundled_agent_guide_in_every_locale() {
        use crate::i18n::{self, Locale};
        use std::path::Path;

        const GUIDE: &str = "agent-readme.md";
        for locale in Locale::ALL {
            let text = i18n::with_locale(locale, tr::help);
            assert!(text.contains(GUIDE), "help in {locale:?} misses {GUIDE}");
            assert!(
                !text.contains("{guide}"),
                "help in {locale:?} left a raw catalog placeholder"
            );
            for option in [
                "--data-dir",
                "--version",
                "--headless",
                "--run-for",
                "--service",
                "--ipc-status",
                "--help",
            ] {
                assert!(text.contains(option), "help in {locale:?} misses {option}");
            }
        }
        let bundled = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../agent-readme.md");
        assert!(bundled.is_file(), "repo-root agent guide is missing");
    }

    #[test]
    fn ipc_status_is_a_plain_flag_that_excludes_run_modes() {
        assert!(!parse(&[]).unwrap().unwrap().ipc_status);
        assert!(parse(&["--ipc-status"]).unwrap().unwrap().ipc_status);
        let with_dir = parse(&["--ipc-status", "--data-dir", "x"])
            .unwrap()
            .unwrap();
        assert!(with_dir.ipc_status);
        assert_eq!(with_dir.data_dir, PathBuf::from("x"));
        for args in [
            &["--ipc-status", "--service"][..],
            &["--ipc-status", "--headless", "--run-for", "3"],
            &["--ipc-status", "--minimized"],
        ] {
            let error = parse(args).err().unwrap();
            assert_eq!(Problem::from_error(&error).code(), "PF1105");
        }
    }

    #[test]
    fn help_never_advertises_unimplemented_switches() {
        let text = tr::help();
        for fabricated in ["--mcp", "--json", "--print-config", "--dry-run", "--tun"] {
            assert!(
                !text.contains(fabricated),
                "help advertises an option that does not exist: {fabricated}"
            );
        }
    }

    #[test]
    fn invalid_args_never_start_with_defaults() {
        for args in [
            &["--data-dir"][..],
            &["--data-dir", ""],
            &["--data-dir", "--headless"],
            &["--data-dir", "a", "--data-dir", "b"],
            &["--headless", "--run-for", "0"],
            &["--headless", "--run-for", "86401"],
            &["--headless", "--run-for", "foo"],
            &["--headles"],
        ] {
            assert!(parse(args).is_err());
        }
        #[cfg(feature = "console")]
        assert!(parse(&["--run-for", "1"]).is_err());
    }

    #[test]
    fn subcommand_parses_global_data_dir_before_or_after() {
        let before = Options::parse(
            ["--data-dir", "tmp-a", "status"]
                .into_iter()
                .map(OsString::from),
        )
        .unwrap();
        let Invocation::Command(cmd_a) = before else {
            panic!("expected command");
        };
        assert!(cmd_a.data_dir_given);
        assert_eq!(cmd_a.data_dir, PathBuf::from("tmp-a"));

        let after = Options::parse(
            ["status", "--data-dir", "tmp-b"]
                .into_iter()
                .map(OsString::from),
        )
        .unwrap();
        let Invocation::Command(cmd_b) = after else {
            panic!("expected command");
        };
        assert!(cmd_b.data_dir_given);
        assert_eq!(cmd_b.data_dir, PathBuf::from("tmp-b"));

        let dup = Options::parse(
            ["--data-dir", "a", "status", "--data-dir", "b"]
                .into_iter()
                .map(OsString::from),
        );
        assert!(dup.is_err());
    }

    #[test]
    fn subcommand_and_language_accept_equals_data_dir() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("preferences.toml"), "language = 'en'").unwrap();
        let eq_flag = format!("--data-dir={}", dir.path().display());

        let lang_args = vec![OsString::from(&eq_flag), OsString::from("status")];
        assert_eq!(explicit_language(&lang_args), Some(Language::En));
        assert!(is_subcommand_invocation(&lang_args));

        for argv in [
            vec![eq_flag.clone(), "status".into()],
            vec!["status".into(), eq_flag.clone()],
        ] {
            let parsed = Options::parse(argv.into_iter().map(OsString::from)).unwrap();
            let Invocation::Command(cmd) = parsed else {
                panic!("expected subcommand");
            };
            assert!(cmd.data_dir_given);
            assert_eq!(cmd.data_dir, dir.path());
        }
        assert!(Options::parse(["--data-dir=", "status"].into_iter().map(OsString::from)).is_err());
    }
}

#[cfg(test)]
mod legacy_dir_tests {
    use super::settle_legacy_dir;

    #[test]
    fn legacy_data_moves_into_the_new_place() {
        let root = tempfile::tempdir().unwrap();
        let legacy = root.path().join("ProxyFilterGUI");
        std::fs::create_dir(&legacy).unwrap();
        std::fs::write(legacy.join("config.toml"), "x").unwrap();
        let target = root
            .path()
            .join("Library/Application Support/ProxyFilterGUI");
        assert_eq!(settle_legacy_dir(&legacy, target.clone()), target);
        assert!(target.join("config.toml").is_file());
        assert!(!legacy.exists());
    }

    #[test]
    fn existing_new_place_wins_and_legacy_is_left_alone() {
        let root = tempfile::tempdir().unwrap();
        let legacy = root.path().join("ProxyFilterGUI");
        let target = root.path().join("new");
        std::fs::create_dir(&legacy).unwrap();
        std::fs::create_dir(&target).unwrap();
        assert_eq!(settle_legacy_dir(&legacy, target.clone()), target);
        assert!(legacy.exists());
    }

    #[test]
    fn a_running_old_instance_keeps_its_directory() {
        let root = tempfile::tempdir().unwrap();
        let legacy = root.path().join("ProxyFilterGUI");
        std::fs::create_dir(&legacy).unwrap();
        let held = std::fs::File::create(legacy.join(".proxyfilter.lock")).unwrap();
        held.try_lock().unwrap();
        let target = root.path().join("new");
        assert_eq!(settle_legacy_dir(&legacy, target.clone()), legacy);
        assert!(!target.exists());
        drop(held);
        assert_eq!(settle_legacy_dir(&legacy, target.clone()), target);
    }
}
