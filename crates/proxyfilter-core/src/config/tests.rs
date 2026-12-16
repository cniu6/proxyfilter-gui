use super::*;
use crate::{export_config_string, import_config_from_str, ExportFormat, ProxyProtocol};
use std::fs;
use tempfile::tempdir;

fn legacy() -> &'static str {
    r#"active_engine = "MixedInbound"
mixed_listen_addr = "localhost:23456"
default_action = { Proxy = "mine" }
[[proxies]]
id = "mine"
name = "Kept"
protocol = "Socks5"
host = "127.0.0.1"
port = 1080
supports_udp = false
healthy = true
latency_ms = 25
tx_bytes = 123
[[rules]]
id = "test"
name = "Editor"
enabled = true
priority = 1
processes = ["app.exe"]
domains = []
cidrs = []
ports = ["443"]
protocol = "Tcp"
action = "Block"
hit_count = 900
[advanced_protection]
handle_direct_connections = false
"#
}

#[test]
fn missing_version_and_v1_v2_migrate_once_without_inventing_state() {
    for header in ["", "schema_version = 1\n", "schema_version = 2\n"] {
        let text = format!("{header}{}", legacy());
        let cfg = decode_toml(&text).unwrap();
        assert_eq!(cfg.schema_version, CURRENT_SCHEMA_VERSION);
        assert_eq!(cfg.default_action, RuleAction::Proxy("mine".into()));
        assert_eq!(cfg.mixed_listen_addr, "localhost:23456");
        assert!(
            cfg.advanced_protection
                .loop_detection
                .infinite_dns_loop_detection
        );
        assert!(!cfg.advanced_protection.handle_direct_connections);
        assert_eq!(cfg.proxies[0].protocol, ProxyProtocol::Socks5);
        assert_eq!(cfg.proxies[0].tx_bytes, 123);
        assert_eq!(cfg.proxies[0].latency_ms, None);
        assert!(!cfg.proxies[0].healthy);
        assert_eq!(cfg.rules[0].hit_count, 0);
        for format in [ExportFormat::Toml, ExportFormat::Json] {
            let text = export_config_string(&cfg, format).unwrap();
            let mut again = import_config_from_str(&text, format).unwrap();
            assert!(!again.migrate_if_needed());
            assert_eq!(
                serde_json::to_value(&cfg).unwrap(),
                serde_json::to_value(&again).unwrap()
            );
        }
    }
    let cfg = decode_json(r#"{"default_action":"Block"}"#).unwrap();
    assert_eq!(cfg.default_action, RuleAction::Block);
    assert!(cfg.rules.is_empty() && cfg.proxies.is_empty() && cfg.nic_bindings.is_empty());
}

#[test]
fn migration_retains_original_until_valid_save_then_backs_it_up_verbatim() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("config.toml");
    let store = PersistenceStore::new(dir.path());
    assert!(store.load_or_default().unwrap().rules.is_empty());
    assert!(!path.exists());
    fs::write(&path, legacy()).unwrap();
    let cfg = store.load_or_default().unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), legacy());
    store.save_config(&cfg).unwrap();
    assert_eq!(
        fs::read_to_string(dir.path().join("config.toml.bak")).unwrap(),
        legacy()
    );
    assert!(fs::read_to_string(path)
        .unwrap()
        .contains(&format!("schema_version = {CURRENT_SCHEMA_VERSION}")));
}

#[test]
fn v3_config_and_proxy_groups_roundtrip_into_v4() {
    let raw = format!(
        "schema_version = 3\n{}{}",
        "default_action = { Proxy = \"grp-main\" }\n",
        r#"[[proxies]]
id = "n1"
name = "Tokyo"
protocol = "Socks5"
host = "127.0.0.1"
port = 1080
supports_udp = true

[[proxy_groups]]
id = "grp-main"
name = "主力选线"
strategy = "AutoFastest"
members = ["n1"]
max_latency_ms = 800
tolerance_ms = 50
fallback_direct = true

[[rules]]
id = "r1"
name = "Browser"
enabled = true
priority = 250
processes = ["chrome.exe"]
domains = []
cidrs = []
ports = []
protocol = "Any"
action = { Proxy = "grp-main" }
notes = "browser traffic"
tags = ["web", "fast"]
"#
    );
    let cfg = decode_toml(&raw).unwrap();
    assert_eq!(cfg.schema_version, CURRENT_SCHEMA_VERSION);
    assert_eq!(cfg.proxy_groups.len(), 1);
    assert_eq!(cfg.proxy_groups[0].name, "主力选线");
    assert_eq!(cfg.rules[0].priority, 250);
    assert_eq!(cfg.rules[0].notes, "browser traffic");
    assert_eq!(cfg.rules[0].tags, vec!["web", "fast"]);
    let toml_out = export_config_string(&cfg, ExportFormat::Toml).unwrap();
    let again = import_config_from_str(&toml_out, ExportFormat::Toml).unwrap();
    assert_eq!(again.proxy_groups, cfg.proxy_groups);
    assert_eq!(again.rules[0].notes, "browser traffic");
}

#[test]
fn unknown_and_future_profiles_cannot_fall_back_or_be_overwritten() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("config.toml");
    let store = PersistenceStore::new(dir.path());
    fs::write(dir.path().join("config.toml.bak"), legacy()).unwrap();
    for source in [
        "schema_version = 999\nactive_engine='new'",
        "[autostart]\nunknown=true",
        "rules_extra = []",
        "mixed_listen_addr = '0.0.0.0:7890'",
        "default_action = { Proxy = 'missing' }",
    ] {
        fs::write(&path, source).unwrap();
        assert!(store.load_or_default().is_err());
        assert!(store.save_config(&AppConfig::default()).is_err());
        assert!(store.rollback_config(&AppConfig::default()).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), source);
    }
    for text in [
        r#"{"schema_version":999}"#,
        r#"{"rules":[],"rules":[]}"#,
        r#"{"schema_version":1,"advanced_protection":{"typo":false}}"#,
        "{}",
        "[]",
    ] {
        assert!(decode_json(text).is_err());
    }
    let mut future = AppConfig {
        schema_version: 888,
        ..AppConfig::default()
    };
    assert!(!future.migrate_if_needed());
    assert_eq!(future.schema_version, 888);
    assert!(export_config_string(&future, ExportFormat::Json).is_err());
}

#[test]
fn recovered_or_rolled_back_profiles_preserve_last_known_good_backup() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("config.toml");
    let backup = dir.path().join("config.toml.bak");
    let store = PersistenceStore::new(dir.path());
    let previous = decode_toml(legacy()).unwrap();
    let candidate = AppConfig::default();
    store.save_config(&previous).unwrap();
    store.save_config(&candidate).unwrap();
    let old = fs::read(&backup).unwrap();
    store.rollback_config(&previous).unwrap();
    assert_eq!(fs::read(&backup).unwrap(), old);
    fs::write(&path, b"[broken").unwrap();
    let (recovered, warning) = store.load_config_with_warning().unwrap();
    assert!(warning.is_some());
    assert_eq!(recovered.default_action, previous.default_action);
    assert_eq!(fs::read(&path).unwrap(), b"[broken");
    store.save_config(&recovered).unwrap();
    assert_eq!(fs::read(&backup).unwrap(), old);
    fs::remove_file(&path).unwrap();
    assert!(store.load_config_with_warning().unwrap().1.is_some());
    fs::write(&path, b"[broken").unwrap();
    fs::write(&backup, b"\xff").unwrap();
    assert!(store.load_or_default().is_err());
    assert!(store.save_config(&candidate).is_err());
    assert_eq!(fs::read(&path).unwrap(), b"[broken");
}

#[test]
fn validation_rejects_bad_listeners_references_and_secrets_before_writing() {
    let dir = tempdir().unwrap();
    let store = PersistenceStore::new(dir.path());
    let mut cfg = decode_toml(legacy()).unwrap();
    for value in [
        "0.0.0.0:80",
        "[::]:8080",
        "localhost:0",
        "127.0.0.1:1080",
        "192.0.2.1:1234",
        "local.test:1080",
    ] {
        cfg.mixed_listen_addr = value.into();
        assert!(store.save_config(&cfg).is_err());
    }
    cfg.mixed_listen_addr = "[::1]:1234".into();
    cfg.validate().unwrap();
    cfg.proxies[0].password = Some("private-value".into());
    assert!(!format!("{cfg:?}").contains("private-value"));
    assert!(store.save_config(&cfg).is_err());
    assert!(!dir.path().join("config.toml").exists());
    for format in [
        ExportFormat::Toml,
        ExportFormat::Json,
        ExportFormat::ProxifierPpx,
        ExportFormat::ClashYaml,
    ] {
        let error = export_config_string(&cfg, format).unwrap_err();
        assert!(!format!("{error:#}").contains("private-value"));
    }
    for text in [
        "password = 'private-value",
        "active_engine = 'private-value'",
    ] {
        assert!(!format!("{:#}", decode_toml(text).unwrap_err()).contains("private-value"));
    }
}

#[test]
fn ledger_preserves_legacy_totals_and_recovers_without_downgrading() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("usage_ledger.json");
    let store = PersistenceStore::new(dir.path());
    fs::write(&path, r#"{"per_app_up_bytes":{"app":123}}"#).unwrap();
    let mut ledger = store.load_ledger().unwrap();
    assert_eq!(ledger.schema_version, 0);
    assert_eq!(ledger.per_app_up_bytes["app"], 123);
    ledger.schema_version = CURRENT_SCHEMA_VERSION;
    ledger.unclassified_up_bytes = 123;
    ledger.proxy_down_bytes = u64::MAX;
    store.save_ledger(&ledger).unwrap();
    assert_eq!(store.load_ledger().unwrap().proxy_down_bytes, u64::MAX);
    fs::write(&path, b"{").unwrap();
    let (recovered, warning) = store.load_ledger_with_warning().unwrap();
    assert!(warning.is_some());
    assert_eq!(recovered.per_app_up_bytes["app"], 123);
    fs::write(&path, r#"{"schema_version":4000}"#).unwrap();
    assert!(store.load_ledger().is_err());
    assert!(store.save_ledger(&ledger).is_err());
}

#[test]
fn backup_write_failure_preserves_original_and_does_not_reuse_staging_names() {
    let dir = tempdir().unwrap();
    let store = PersistenceStore::new(dir.path());
    let path = dir.path().join("config.toml");
    let staging = dir.path().join("config.toml.tmp");
    fs::write(&staging, "unrelated").unwrap();
    store.save_config(&AppConfig::default()).unwrap();
    let previous = fs::read(&path).unwrap();
    fs::create_dir(dir.path().join("config.toml.bak")).unwrap();
    assert!(store.save_config(&decode_toml(legacy()).unwrap()).is_err());
    assert_eq!(fs::read(&path).unwrap(), previous);
    assert_eq!(fs::read_to_string(staging).unwrap(), "unrelated");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o077, 0);
    }
}

#[test]
fn duplicate_ledger_ids_do_not_silently_discard_prior_bytes() {
    let dir = tempdir().unwrap();
    let store = PersistenceStore::new(dir.path());
    let path = dir.path().join("usage_ledger.json");
    for map in ["per_app_up_bytes", "per_app_down_bytes", "per_proxy_bytes"] {
        let raw = format!(r#"{{"{map}":{{"app":80,"app":1}}}}"#);
        fs::write(&path, &raw).unwrap();
        assert!(store.load_ledger().is_err());
        assert!(store.save_ledger(&UsageLedger::default()).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), raw);
    }
}

#[test]
fn a_fresh_profile_opens_no_port_and_saved_choices_are_kept() {
    // New installs start with TUN, which listens on nothing,
    // and nothing starts until the user presses Start.
    let fresh = AppConfig::default();
    assert_eq!(fresh.active_engine, DEFAULT_ENGINE);
    assert_eq!(DEFAULT_ENGINE, EngineMode::Tun);
    assert!(!fresh.auto_start_listener);
    // A profile that does not name a mode gets the same default.
    let unnamed = decode_json(r#"{"default_action":"Block"}"#).unwrap();
    assert_eq!(unnamed.active_engine, EngineMode::Tun);
    // A mode the user saved is never replaced by the new default.
    let saved = decode_toml(legacy()).unwrap();
    assert_eq!(saved.active_engine, EngineMode::MixedInbound);
}

#[test]
fn v4_pac_fields_migrate_to_v5_drop_on_save_and_still_reject_unknowns() {
    use crate::issue::Issue;

    let v4_mixed = r#"schema_version = 4
active_engine = "MixedInbound"
manual_pac_enabled = false
mixed_listen_addr = "127.0.0.1:17890"
default_action = "Direct"
"#;
    let dir = tempdir().unwrap();
    let path = dir.path().join("config.toml");
    let backup = dir.path().join("config.toml.bak");
    let store = PersistenceStore::new(dir.path());
    fs::write(&path, v4_mixed).unwrap();
    fs::write(&backup, v4_mixed).unwrap();

    // Load succeeds without modifying the on-disk file yet.
    let cfg = store.load_or_default().unwrap();
    assert_eq!(cfg.schema_version, CURRENT_SCHEMA_VERSION);
    assert_eq!(cfg.active_engine, EngineMode::MixedInbound);
    assert_eq!(fs::read_to_string(&path).unwrap(), v4_mixed);

    // Saving backs up the original v4 file verbatim and writes clean v5 without manual_pac_enabled.
    store.save_config(&cfg).unwrap();
    assert_eq!(fs::read_to_string(&backup).unwrap(), v4_mixed);
    let saved_toml = fs::read_to_string(&path).unwrap();
    assert!(saved_toml.contains(&format!("schema_version = {CURRENT_SCHEMA_VERSION}")));
    assert!(!saved_toml.contains("manual_pac_enabled"));
    assert!(!saved_toml.contains("SystemProxyPac"));
    assert_eq!(
        store.load_or_default().unwrap().active_engine,
        EngineMode::MixedInbound
    );

    // Legacy v4 config with SystemProxyPac + manual_pac_enabled = true maps cleanly to MixedInbound.
    let v4_pac_toml = r#"schema_version = 4
active_engine = "SystemProxyPac"
manual_pac_enabled = true
mixed_listen_addr = "127.0.0.1:17890"
default_action = "Direct"
"#;
    let migrated_toml = decode_toml(v4_pac_toml).unwrap();
    assert_eq!(migrated_toml.schema_version, CURRENT_SCHEMA_VERSION);
    assert_eq!(migrated_toml.active_engine, EngineMode::MixedInbound);

    let v4_pac_json = r#"{"schema_version":4,"active_engine":"SystemProxyPac","manual_pac_enabled":true,"default_action":"Direct"}"#;
    let migrated_json = decode_json(v4_pac_json).unwrap();
    assert_eq!(migrated_json.schema_version, CURRENT_SCHEMA_VERSION);
    assert_eq!(migrated_json.active_engine, EngineMode::MixedInbound);

    // Unknown fields alongside retired PAC fields are still rejected (PF3003).
    let v4_with_unknown = format!("{v4_mixed}unexpected_future_key = true\n");
    let err = decode_toml(&v4_with_unknown).unwrap_err();
    assert_eq!(err.downcast_ref::<Issue>(), Some(&Issue::UnknownFields));

    // Fresh v5 files must reject retired PAC fields/variants rather than carrying them forward.
    let v5_with_pac_field = format!(
        "schema_version = {CURRENT_SCHEMA_VERSION}\nactive_engine = \"MixedInbound\"\nmanual_pac_enabled = false\n"
    );
    let err = decode_toml(&v5_with_pac_field).unwrap_err();
    assert_eq!(err.downcast_ref::<Issue>(), Some(&Issue::UnknownFields));

    let v5_with_pac_engine =
        format!("schema_version = {CURRENT_SCHEMA_VERSION}\nactive_engine = \"SystemProxyPac\"\n");
    let err = decode_toml(&v5_with_pac_engine).unwrap_err();
    assert_eq!(err.downcast_ref::<Issue>(), Some(&Issue::InvalidFields));

    let v5_json_pac_engine = format!(
        r#"{{"schema_version":{CURRENT_SCHEMA_VERSION},"active_engine":"SystemProxyPac"}}"#
    );
    let err = decode_json(&v5_json_pac_engine).unwrap_err();
    assert_eq!(err.downcast_ref::<Issue>(), Some(&Issue::InvalidFields));

    // Future schema versions remain rejected (PF3001).
    let future = format!("schema_version = {}\n", CURRENT_SCHEMA_VERSION + 1);
    let err = decode_toml(&future).unwrap_err();
    assert_eq!(err.downcast_ref::<Issue>(), Some(&Issue::FutureVersion));
}
