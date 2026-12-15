use super::*;
use crate::i18n::{self, Locale};
use proxyfilter_core::{Language, Preferences};

fn changed() -> Preferences {
    Preferences {
        language: Language::En,
        retention_days: 7,
    }
}

#[test]
fn preferences_round_trip_without_mutating_routing_or_switching_the_worker_language() {
    let (dir, core, _) = fixture();
    let primary = dir.path().join("config.toml");
    let original = fs::read(&primary).unwrap();
    assert_eq!(core.preferences(), Preferences::default());
    assert!(!dir.path().join("preferences.toml").exists());
    i18n::with_locale(Locale::Zh, || {
        core.save_preferences(changed()).unwrap();
        assert_eq!(i18n::current(), Locale::Zh);
    });
    assert_eq!(core.preferences(), changed());
    assert_eq!(core.config_revision(), 1);
    assert_eq!(fs::read(&primary).unwrap(), original);
    let invalid = Preferences {
        retention_days: 0,
        ..changed()
    };
    assert!(core.save_preferences(invalid).is_err());
    assert_eq!(core.preferences(), changed());
    core.clear_logs().unwrap();
    core.shutdown().unwrap();
    let next = UnifiedCore::boot(dir.path().to_owned()).unwrap();
    assert_eq!(next.preferences(), changed());
    assert!(core.save_preferences(Preferences::default()).is_err());
    assert!(core.clear_logs().is_err());
    assert_eq!(next.preferences(), changed());
}

#[test]
fn incompatible_preferences_warn_in_both_languages_without_leaking_or_overwriting() {
    let dir = profile(free_addr());
    let path = dir.path().join("preferences.toml");
    let private = "schema_version = 888\nlanguage = 'private-token'\n";
    fs::write(&path, private).unwrap();
    let core = UnifiedCore::boot(dir.path().to_owned()).unwrap();
    assert_eq!(core.engine_status(), EngineStatus::Running);
    assert_eq!(core.preferences(), Preferences::default());
    let english = i18n::with_locale(Locale::En, || core.diagnostic().unwrap());
    let chinese = i18n::with_locale(Locale::Zh, || core.diagnostic().unwrap());
    assert_ne!(english, chinese);
    for warning in [english, chinese] {
        assert!(warning.contains("PF2001"));
        assert!(!warning.contains("private-token"));
        assert!(!warning.contains(&dir.path().to_string_lossy().to_string()));
    }
    assert!(core.save_preferences(changed()).is_err());
    assert_eq!(core.preferences(), Preferences::default());
    assert_eq!(fs::read_to_string(&path).unwrap(), private);
}

#[test]
fn logging_failure_does_not_undo_a_durable_preference_change() {
    let dir = profile(free_addr());
    let path = dir.path().join("logs");
    fs::write(&path, b"reserved").unwrap();
    let core = UnifiedCore::boot(dir.path().to_owned()).unwrap();
    assert_eq!(core.engine_status(), EngineStatus::Running);
    assert!(!core.journal().available());
    core.save_preferences(changed()).unwrap();
    assert_eq!(core.preferences(), changed());
    assert_eq!(
        core.lifecycle
            .persistence
            .load_preferences_with_warning()
            .unwrap()
            .0,
        changed()
    );
    assert!(core.diagnostic().unwrap().contains("PF2003"));
    assert!(core.clear_logs().is_err());
    assert_eq!(fs::read(path).unwrap(), b"reserved");
}

#[test]
fn lock_conflict_and_shutdown_never_reopen_a_closed_journal() {
    let (dir, core, _) = fixture();
    core.clear_logs().unwrap();
    let logs = dir.path().join("logs");
    let files = || fs::read_dir(&logs).unwrap().count();
    let before = files();
    assert!(UnifiedCore::boot(dir.path().to_owned()).is_err());
    core.shutdown().unwrap();
    core.journal().record("PF1030");
    assert_eq!(files(), before);
}
