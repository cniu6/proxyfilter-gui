//! Only an unambiguous, explicitly named directory may influence help and error language.

use crate::{i18n::cli as tr, problem::Problem};
use anyhow::{bail, ensure, Context, Result};
use proxyfilter_core::{Language, PersistenceStore};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::Duration;

const LEGACY_DATA_DIR_NAME: &str = "ProxyFiterGUI";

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
    pub(crate) is_default_dir: bool,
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

impl Options {
    /// Return `None` for help and never substitute the user's real profile on malformed input.
    pub(crate) fn parse(args: impl IntoIterator<Item = OsString>) -> Result<Option<Self>> {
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
                Some("-h" | "--help") => return Ok(None),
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
        let is_default_dir = data_dir.is_none();
        Ok(Some(Self {
            data_dir: data_dir.unwrap_or_else(default_data_dir),
            is_default_dir,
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
        return std::env::var_os("HOME")
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."))
            .join(".local/share/proxyfiltergui");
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

/// One-time non-destructive migration from legacy default data directories.
/// Runs only when `target` does not yet contain `config.toml`; never deletes
/// legacy files or copies `.lock` handles.
pub(crate) fn migrate_legacy_data_dir_if_needed(target: &Path) {
    #[cfg(target_os = "linux")]
    {
        // Linux builds first stored directly in `$HOME/ProxyFilterGUI`; the
        // older misspelled directory is still migrated when no newer data exists.
        if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
            migrate_legacy_between(&home.join("ProxyFilterGUI"), target);
            migrate_legacy_between(&home.join(LEGACY_DATA_DIR_NAME), target);
        }
        return;
    }
    #[cfg(not(target_os = "linux"))]
    {
        let Some(parent) = target.parent() else {
            return;
        };
        let legacy = parent.join(LEGACY_DATA_DIR_NAME);
        migrate_legacy_between(&legacy, target);
    }
}

fn migrate_legacy_between(legacy: &Path, target: &Path) {
    if !legacy.is_dir() || target.join("config.toml").exists() {
        return;
    }
    if std::fs::create_dir_all(target).is_err() {
        return;
    }
    // A surviving backup in the target is newer local data than the legacy
    // store. Recovery must use it instead of letting the migration recreate
    // a stale primary config that shadows the backup.
    let preserve_target_config_backup = target.join("config.toml.bak").is_file();
    for name in [
        "config.toml",
        "config.toml.bak",
        "preferences.toml",
        "preferences.toml.bak",
        "ui_prefs.toml",
        "profile_order.json",
        "usage_ledger.json",
        "usage_ledger.json.bak",
    ] {
        if preserve_target_config_backup && matches!(name, "config.toml" | "config.toml.bak") {
            continue;
        }
        let src = legacy.join(name);
        let dst = target.join(name);
        if src.is_file() && !dst.exists() {
            let _ = std::fs::copy(&src, &dst);
        }
    }
    let src_profiles = legacy.join("profiles");
    if src_profiles.is_dir() {
        let dst_profiles = target.join("profiles");
        if std::fs::create_dir_all(&dst_profiles).is_ok() {
            if let Ok(entries) = std::fs::read_dir(&src_profiles) {
                for entry in entries.flatten() {
                    let path = entry.path();
                    if path.is_file() {
                        if let Some(file_name) = path.file_name() {
                            let dst = dst_profiles.join(file_name);
                            if !dst.exists() {
                                let _ = std::fs::copy(&path, &dst);
                            }
                        }
                    }
                }
            }
        }
    }
    migrate_locale_tree(&legacy.join("locales"), &target.join("locales"), 2);
}

fn migrate_locale_tree(src: &Path, dst: &Path, depth: usize) {
    const MAX_PACK_FILE_BYTES: u64 = 256 * 1024;

    let Ok(meta) = std::fs::symlink_metadata(src) else {
        return;
    };
    if meta.file_type().is_symlink() {
        return;
    }
    if meta.is_file() {
        if meta.len() <= MAX_PACK_FILE_BYTES
            && src
                .extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("json"))
            && !dst.exists()
        {
            if let Some(parent) = dst.parent() {
                if std::fs::create_dir_all(parent).is_ok() {
                    let _ = std::fs::copy(src, dst);
                }
            }
        }
        return;
    }
    if !meta.is_dir() || depth == 0 {
        return;
    }
    if std::fs::create_dir_all(dst).is_err() {
        return;
    }
    if let Ok(entries) = std::fs::read_dir(src) {
        for entry in entries.flatten() {
            migrate_locale_tree(&entry.path(), &dst.join(entry.file_name()), depth - 1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<Option<Options>> {
        Options::parse(args.iter().map(OsString::from))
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

    #[test]
    fn legacy_data_dir_migrates_once_without_overwriting_existing_target() {
        let root = tempfile::tempdir().unwrap();
        let legacy = root.path().join("ProxyFiterGUI");
        let target = root.path().join("ProxyFilterGUI");
        std::fs::create_dir_all(legacy.join("profiles")).unwrap();
        std::fs::write(legacy.join("config.toml"), "default_action = \"Direct\"\n").unwrap();
        std::fs::write(legacy.join("ui_prefs.toml"), "theme = \"dark\"\n").unwrap();
        std::fs::write(legacy.join(".proxyfiter.lock"), "").unwrap();
        std::fs::write(
            legacy.join("profiles").join("work.toml"),
            "name = \"Work\"\n",
        )
        .unwrap();

        migrate_legacy_between(&legacy, &target);
        assert_eq!(
            std::fs::read_to_string(target.join("config.toml")).unwrap(),
            "default_action = \"Direct\"\n"
        );
        assert_eq!(
            std::fs::read_to_string(target.join("ui_prefs.toml")).unwrap(),
            "theme = \"dark\"\n"
        );
        assert!(target.join("profiles").join("work.toml").is_file());
        assert!(!target.join(".proxyfiter.lock").exists());

        // Subsequent calls must never overwrite an existing target config.
        std::fs::write(target.join("config.toml"), "default_action = \"Block\"\n").unwrap();
        migrate_legacy_between(&legacy, &target);
        assert_eq!(
            std::fs::read_to_string(target.join("config.toml")).unwrap(),
            "default_action = \"Block\"\n"
        );
    }

    #[test]
    fn legacy_config_does_not_shadow_a_target_backup() {
        let root = tempfile::tempdir().unwrap();
        let legacy = root.path().join("legacy");
        let target = root.path().join("target");
        std::fs::create_dir_all(&legacy).unwrap();
        std::fs::create_dir_all(&target).unwrap();
        std::fs::write(legacy.join("config.toml"), "default_action = \"Direct\"\n").unwrap();
        std::fs::write(legacy.join("config.toml.bak"), "stale backup").unwrap();
        std::fs::write(target.join("config.toml.bak"), "newer backup").unwrap();

        migrate_legacy_between(&legacy, &target);
        assert!(!target.join("config.toml").exists());
        assert_eq!(
            std::fs::read_to_string(target.join("config.toml.bak")).unwrap(),
            "newer backup"
        );
    }

    #[test]
    fn legacy_language_packs_migrate_without_overwriting_target_files() {
        let root = tempfile::tempdir().unwrap();
        let legacy = root.path().join("legacy");
        let target = root.path().join("target");
        std::fs::create_dir_all(legacy.join("locales/ko-KR")).unwrap();
        std::fs::create_dir_all(target.join("locales/ko-KR")).unwrap();
        std::fs::write(
            legacy.join("locales/ko-KR/shell.json"),
            "{\"quit\":\"종료\"}",
        )
        .unwrap();
        std::fs::write(
            legacy.join("locales/fr-FR.json"),
            "{\"shell\":{\"quit\":\"Quitter\"}}",
        )
        .unwrap();
        std::fs::write(target.join("locales/ko-KR/shell.json"), "target").unwrap();

        migrate_legacy_between(&legacy, &target);
        assert_eq!(
            std::fs::read_to_string(target.join("locales/ko-KR/shell.json")).unwrap(),
            "target"
        );
        assert_eq!(
            std::fs::read_to_string(target.join("locales/fr-FR.json")).unwrap(),
            "{\"shell\":{\"quit\":\"Quitter\"}}"
        );
    }
}
