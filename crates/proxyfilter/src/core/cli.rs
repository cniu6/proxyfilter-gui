//! Only an unambiguous, explicitly named directory may influence help and error language.

use crate::{i18n::cli as tr, problem::Problem};
use anyhow::{bail, ensure, Context, Result};
use proxyfilter_core::{Language, PersistenceStore};
use std::ffi::OsString;
use std::path::PathBuf;
use std::time::Duration;

const NEED_DIR: Problem = Problem::new(tr::missing_dir, "PF1102");

/// Read only preferences. No default location, lock, journal or profile is opened here.
pub(crate) fn explicit_language(args: &[OsString]) -> Option<Language> {
    let mut flags = args
        .iter()
        .enumerate()
        .filter(|(_, flag)| *flag == "--data-dir");
    let (index, _) = flags.next()?;
    let path = args.get(index + 1)?;
    if flags.next().is_some() || path.is_empty() || path.to_string_lossy().starts_with('-') {
        return None;
    }
    let (prefs, _) = PersistenceStore::new(path)
        .load_preferences_with_warning()
        .ok()?;
    Some(prefs.language)
}

/// Parsed options; a build without desktop support always runs headlessly.
pub(crate) struct Options {
    pub(crate) data_dir: PathBuf,
    pub(crate) headless: bool,
    /// Start the window minimized (used by sign-in autostart).
    #[cfg_attr(not(feature = "desktop"), allow(dead_code))]
    pub(crate) minimized: bool,
    /// Run as a Windows Service Control Manager process.
    pub(crate) service: bool,
    /// Nonce written back after an elevated UAC launch verifies its admin token.
    pub(crate) elevated_verify: Option<String>,
    /// Target engine or service action to automatically activate after elevation.
    #[cfg_attr(not(feature = "desktop"), allow(dead_code))]
    pub(crate) auto_activate: Option<crate::elevation::ElevationTarget>,
    pub(crate) run_for: Option<Duration>,
}

/// Read-only commands return before constructing a profile or starting the runtime.
pub(crate) enum Invocation {
    Help,
    Version,
    Run(Options),
}

impl Options {
    /// Never substitute the user's real profile on malformed input.
    pub(crate) fn parse(args: impl IntoIterator<Item = OsString>) -> Result<Invocation> {
        let mut args = args.into_iter();
        let mut data_dir = None;
        let mut headless = !cfg!(feature = "desktop");
        let mut minimized = false;
        let mut service = false;
        let mut elevated_verify = None;
        let mut auto_activate = None;
        let mut run_for = None;
        while let Some(flag) = args.next() {
            match flag.to_str() {
                Some("-h" | "--help") => return Ok(Invocation::Help),
                Some("-V" | "--version") => return Ok(Invocation::Version),
                Some("--headless") => headless = true,
                Some("--minimized") => minimized = true,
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
        Ok(Invocation::Run(Self {
            data_dir: data_dir.unwrap_or_else(default_data_dir),
            headless,
            minimized,
            service,
            elevated_verify,
            auto_activate,
            run_for,
        }))
    }
}

/// `%LOCALAPPDATA%\ProxyFilterGUI` on Windows; Linux follows the XDG base
/// directory specification instead of creating a capitalized folder in `$HOME`.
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
        std::env::var_os("HOME")
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."))
            .join(".local/share/proxyfiltergui")
    }
    #[cfg(not(target_os = "linux"))]
    {
        std::env::var_os("LOCALAPPDATA")
            .or_else(|| std::env::var_os("HOME"))
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."))
            .join("ProxyFilterGUI")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<Option<Options>> {
        Ok(match Options::parse(args.iter().map(OsString::from))? {
            Invocation::Run(opts) => Some(opts),
            Invocation::Help | Invocation::Version => None,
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
                "--help",
            ] {
                assert!(text.contains(option), "help in {locale:?} misses {option}");
            }
        }
        let bundled = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../agent-readme.md");
        assert!(bundled.is_file(), "repo-root agent guide is missing");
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
        #[cfg(feature = "desktop")]
        assert!(parse(&["--run-for", "1"]).is_err());
    }
}
