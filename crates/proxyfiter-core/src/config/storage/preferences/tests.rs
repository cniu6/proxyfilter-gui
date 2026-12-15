use super::*;
use crate::{export_config_string, import_config_from_str, AppConfig, ExportFormat};
use std::fs;
use tempfile::tempdir;

#[test]
fn missing_preferences_do_not_create_files_or_affect_routing_exchange() {
    let dir = tempdir().unwrap();
    let root = dir.path().join("empty");
    let store = PersistenceStore::new(&root);
    assert_eq!(
        store.load_preferences_with_warning().unwrap(),
        (
            Preferences {
                language: Language::System,
                retention_days: 14
            },
            None
        )
    );
    assert!(!root.exists());
    let prefs = Preferences {
        language: Language::En,
        retention_days: 7,
    };
    store.save_preferences(&prefs).unwrap();
    let bytes = fs::read(root.join("preferences.toml")).unwrap();
    for format in [
        ExportFormat::Json,
        ExportFormat::Toml,
        ExportFormat::ProxifierPpx,
        ExportFormat::ClashYaml,
    ] {
        let exported = export_config_string(&AppConfig::default(), format).unwrap();
        assert!(!exported.contains("language") && !exported.contains("retention_days"));
        let imported = import_config_from_str(&exported, format).unwrap();
        store.save_config(&imported).unwrap();
    }
    assert_eq!(fs::read(root.join("preferences.toml")).unwrap(), bytes);
    assert_eq!(
        store.load_preferences_with_warning().unwrap(),
        (prefs, None)
    );
    assert!(!root.join("preferences.toml.bak").exists());
}

#[test]
fn preference_wire_values_and_atomic_backup_round_trip() {
    let dir = tempdir().unwrap();
    let store = PersistenceStore::new(dir.path());
    let path = dir.path().join("preferences.toml");
    let backup = dir.path().join("preferences.toml.bak");
    for (language, tag, retention_days) in [
        (Language::System, "system", 14),
        (Language::En, "en", 1),
        (Language::Zh, "zh-CN", 90),
        (Language::ZhTw, "zh-TW", 30),
        (Language::Ja, "ja-JP", 7),
    ] {
        let prefs = Preferences {
            language,
            retention_days,
        };
        let previous = fs::read(&path).ok();
        store.save_preferences(&prefs).unwrap();
        let data = fs::read_to_string(&path).unwrap();
        assert_eq!(data.parse::<toml::Table>().unwrap().len(), 3);
        assert!(data.contains("schema_version = 1"));
        assert!(data.contains(&format!("language = \"{tag}\"")));
        assert!(data.contains(&format!("retention_days = {retention_days}")));
        assert_eq!(
            store.load_preferences_with_warning().unwrap(),
            (prefs, None)
        );
        assert_eq!(fs::read(&backup).ok(), previous);
    }
    let primary = fs::read(&path).unwrap();
    let prior = fs::read(&backup).unwrap();
    for retention_days in [0, 91, u16::MAX] {
        assert!(store
            .save_preferences(&Preferences {
                retention_days,
                ..Default::default()
            })
            .is_err());
    }
    assert_eq!(fs::read(&path).unwrap(), primary);
    assert_eq!(fs::read(&backup).unwrap(), prior);
    assert!(!dir.path().join("config.toml").exists());
}

#[test]
fn corrupt_primary_uses_backup_in_memory_only_and_never_exposes_contents() {
    let dir = tempdir().unwrap();
    let store = PersistenceStore::new(dir.path());
    let path = dir.path().join("preferences.toml");
    let backup = dir.path().join("preferences.toml.bak");
    let previous = "language = 'zh-CN'";
    fs::write(&backup, previous).unwrap();
    let expected = Preferences {
        language: Language::Zh,
        ..Default::default()
    };
    let (value, notice) = store.load_preferences_with_warning().unwrap();
    assert_eq!(value, expected);
    assert!(notice.is_some() && !path.exists());
    for bytes in [b"language = 'SECRET".as_slice(), b"\xff", b""] {
        fs::write(&path, bytes).unwrap();
        let (value, notice) = store.load_preferences_with_warning().unwrap();
        assert_eq!(value, expected);
        assert!(!notice.unwrap().contains("SECRET"));
        let error = store.save_preferences(&Preferences::default()).unwrap_err();
        assert!(!format!("{error:#}").contains("SECRET"));
        assert_eq!(fs::read(&path).unwrap(), bytes);
        assert_eq!(fs::read_to_string(&backup).unwrap(), previous);
    }
}

#[test]
fn unsupported_or_invalid_preferences_do_not_hide_future_data_or_break_startup() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("preferences.toml");
    let backup = dir.path().join("preferences.toml.bak");
    let store = PersistenceStore::new(dir.path());
    let prior = "language = 'en'";
    fs::write(&backup, prior).unwrap();
    for raw in [
        "schema_version = 2\nlanguage = 'en'",
        "language = 'SECRET'",
        "retention_days = 0",
        "retention_days = 91",
        "extra = 'SECRET'",
        "schema_version = -1",
    ] {
        fs::write(&path, raw).unwrap();
        let (value, warning) = store.load_preferences_with_warning().unwrap();
        assert_eq!(value, Preferences::default());
        assert!(!warning.unwrap().contains("SECRET"));
        let error = store.save_preferences(&Preferences::default()).unwrap_err();
        assert!(!format!("{error:#}").contains("SECRET"));
        assert!(store.load_or_default().is_ok());
        assert_eq!(fs::read_to_string(&path).unwrap(), raw);
        assert_eq!(fs::read_to_string(&backup).unwrap(), prior);
    }
    fs::write(&path, prior).unwrap();
    fs::write(&backup, "schema_version = 99").unwrap();
    assert!(store.save_preferences(&Preferences::default()).is_err());
    assert_eq!(fs::read_to_string(&path).unwrap(), prior);
    assert_eq!(fs::read_to_string(&backup).unwrap(), "schema_version = 99");
}

#[test]
fn inaccessible_or_oversized_preferences_do_not_prevent_routing() {
    let dir = tempdir().unwrap();
    let store = PersistenceStore::new(dir.path());
    let path = dir.path().join("preferences.toml");
    fs::create_dir(&path).unwrap();
    assert!(store.load_preferences_with_warning().unwrap().1.is_some());
    assert!(store.save_preferences(&Preferences::default()).is_err());
    assert!(path.is_dir());
    fs::remove_dir(&path).unwrap();
    fs::write(&path, vec![b' '; MAX_BYTES + 1]).unwrap();
    assert!(store.load_preferences_with_warning().unwrap().1.is_some());
    assert!(store.save_preferences(&Preferences::default()).is_err());
    assert_eq!(fs::read(&path).unwrap().len(), MAX_BYTES + 1);
}
