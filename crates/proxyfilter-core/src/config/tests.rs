use super::*;
use crate::{export_config_string, import_config_from_str, ExportFormat, ProxyProtocol};
use std::fs;
use tempfile::tempdir;

#[test]
fn multi_port_settings_roundtrip_without_granting_imported_access() {
    let raw = r#"schema_version = 5
tun_ipv6 = true
[[proxy_ports]]
id = 'office'
name = 'Office'
listen_addr = '[::1]:9988'
enabled = true
follow_rules = true
"#;
    let cfg = decode_toml(raw).expect("explicit independent ports and IPv6 must be supported");
    let saved = toml::to_string(&cfg).unwrap();
    assert!(saved.contains("office"));
    let shared = export_config_string(&cfg, ExportFormat::Toml).unwrap();
    assert!(!shared.contains("office"));
    let imported = import_config_from_str(raw, ExportFormat::Toml).unwrap();
    assert!(!toml::to_string(&imported).unwrap().contains("office"));
}

fn sample() -> &'static str {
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
[advanced_protection]
handle_direct_connections = false
"#
}

#[test]
fn v1_and_minimal_profiles_decode_and_roundtrip_without_inventing_state() {
    for header in ["", "schema_version = 1\n"] {
        let text = format!("{header}{}", sample());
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
        assert_eq!(cfg.proxies[0].latency_ms, None);
        assert!(!cfg.proxies[0].healthy);
        assert_eq!(cfg.rules[0].hit_count, 0);
        for format in [ExportFormat::Toml, ExportFormat::Json] {
            let text = export_config_string(&cfg, format).unwrap();
            let again = import_config_from_str(&text, format).unwrap();
            assert_eq!(
                serde_json::to_value(&cfg).unwrap(),
                serde_json::to_value(&again).unwrap()
            );
        }
    }
    let cfg = decode_json(r#"{"default_action":"Block"}"#).unwrap();
    assert_eq!(cfg.default_action, RuleAction::Block);
    assert!(cfg.rules.is_empty() && cfg.proxies.is_empty());
}

#[test]
fn save_retains_original_until_valid_write_then_backs_it_up_verbatim() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("config.toml");
    let store = PersistenceStore::new(dir.path());
    assert!(store.load_or_default().unwrap().rules.is_empty());
    assert!(!path.exists());
    fs::write(&path, sample()).unwrap();
    let cfg = store.load_or_default().unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), sample());
    store.save_config(&cfg).unwrap();
    assert_eq!(
        fs::read_to_string(dir.path().join("config.toml.bak")).unwrap(),
        sample()
    );
    assert!(fs::read_to_string(path)
        .unwrap()
        .contains(&format!("schema_version = {CURRENT_SCHEMA_VERSION}")));
}

#[test]
fn proxy_groups_and_rule_metadata_roundtrip_cleanly() {
    let raw = format!(
        "schema_version = {CURRENT_SCHEMA_VERSION}\n{}{}",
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
"#
    );
    let cfg = decode_toml(&raw).unwrap();
    assert_eq!(cfg.schema_version, CURRENT_SCHEMA_VERSION);
    assert_eq!(cfg.proxy_groups.len(), 1);
    assert_eq!(cfg.proxy_groups[0].name, "主力选线");
    assert_eq!(cfg.rules[0].priority, 250);
    let toml_out = export_config_string(&cfg, ExportFormat::Toml).unwrap();
    let again = import_config_from_str(&toml_out, ExportFormat::Toml).unwrap();
    assert_eq!(again.proxy_groups, cfg.proxy_groups);
}

#[test]
fn unknown_and_future_profiles_cannot_fall_back_or_be_overwritten() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("config.toml");
    let store = PersistenceStore::new(dir.path());
    fs::write(dir.path().join("config.toml.bak"), sample()).unwrap();
    for source in [
        "schema_version = 999\nactive_engine='new'",
        "[dns_and_leak]\nunknown=true",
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
    let future = AppConfig {
        schema_version: 888,
        ..AppConfig::default()
    };
    assert!(export_config_string(&future, ExportFormat::Json).is_err());
}

#[test]
fn recovered_or_rolled_back_profiles_preserve_last_known_good_backup() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("config.toml");
    let backup = dir.path().join("config.toml.bak");
    let store = PersistenceStore::new(dir.path());
    let previous = decode_toml(sample()).unwrap();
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
    let mut cfg = decode_toml(sample()).unwrap();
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
fn node_host_validation_accepts_bracketed_ipv6_and_rejects_malformed_brackets() {
    let dir = tempdir().unwrap();
    let store = PersistenceStore::new(dir.path());
    let mut cfg = decode_toml(sample()).unwrap();
    for host in ["::1", "[::1]", "[2001:db8::1]"] {
        cfg.proxies[0].host = host.into();
        cfg.validate().unwrap();
        store.save_config(&cfg).unwrap();
    }
    for host in ["[::1", "::1]", "[example.org]", "[::gg]"] {
        cfg.proxies[0].host = host.into();
        assert!(cfg.validate().is_err(), "{host} must not pass as a host");
    }
}

#[test]
fn bracketed_ip_hosts_load_bare_and_still_count_as_a_self_loop() {
    assert_eq!(crate::bare_ip_host("[::1]"), "::1");
    assert_eq!(crate::bare_ip_host("[127.0.0.1]"), "127.0.0.1");
    assert_eq!(crate::bare_ip_host("[example.org]"), "[example.org]");
    assert_eq!(crate::bare_ip_host("::1"), "::1");
    let raw = sample().replace(r#"host = "127.0.0.1""#, r#"host = "[2001:db8::1]""#);
    let cfg = decode_toml(&raw).unwrap();
    assert_eq!(cfg.proxies[0].host, "2001:db8::1");
    // A node kept in memory with brackets is still caught pointing at the listener.
    let mut cfg = decode_toml(sample()).unwrap();
    cfg.proxies[0].host = "[127.0.0.1]".into();
    cfg.proxies[0].port = cfg.listener().unwrap().port();
    assert!(
        cfg.validate().is_err(),
        "a bracketed listener address is a loop"
    );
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
    assert!(store.save_config(&decode_toml(sample()).unwrap()).is_err());
    assert_eq!(fs::read(&path).unwrap(), previous);
    assert_eq!(fs::read_to_string(staging).unwrap(), "unrelated");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o077, 0);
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
    let saved = decode_toml(sample()).unwrap();
    assert_eq!(saved.active_engine, EngineMode::MixedInbound);
}

#[test]
fn strict_schema_allows_removed_dev_fields_and_rejects_unknown_or_future_versions() {
    use crate::issue::Issue;

    // Earlier v0.1.0 pre-release configs on existing machines load cleanly without PF3001/PF3003.
    let dev_cfg = decode_toml(
        "schema_version = 4\nmanual_pac_enabled = false\ndns_hijack = true\nnic_bindings = []\n\
         [dns_and_leak]\ndns_mode = \"CoexistWithUpstreamCore\"\nbootstrap_dns = \"223.5.5.5:53\"\n\
         remote_dns = \"https://1.1.1.1/dns-query\"\nstrict_route_anti_dns_leak = true\n\
         cig_sandbox_auto_fallback = true\n\
         [advanced_protection.loop_detection]\nauto_exempt_core_instead_of_disable = true\n\
         [advanced_protection.profile_encryption]\nenabled = false\nkdf_algorithm = \"argon2id-v1\"\n\
         [advanced_protection.service_scope]\nhandle_system_services = false\nservice_name = \"ProxyFiterService\"\n\
         [advanced_protection.http_proxy_compat]\nenable_connect_keep_alive = true\ncustom_proxy_agent = \"ProxyFiterGUI/0.1\"\n\
         [autostart]\nlaunch_on_login = false\n",
    )
    .unwrap();
    assert_eq!(dev_cfg.schema_version, CURRENT_SCHEMA_VERSION);

    for (unknown_toml, expected_key) in [
        ("schema_version = 1\nunexpected_flag = true\n", "unexpected_flag"),
        (
            "schema_version = 1\n[[rules]]\nid='r1'\nname='R'\nenabled=true\npriority=1\nprocesses=[]\ndomains=[]\ncidrs=[]\nports=[]\nprotocol='Any'\naction='Direct'\nhit_count=5\n",
            "rules.0.hit_count",
        ),
    ] {
        let err = decode_toml(unknown_toml).unwrap_err();
        assert_eq!(err.downcast_ref::<Issue>(), Some(&Issue::UnknownFields));
        let diag = err
            .chain()
            .find_map(|e| e.downcast_ref::<crate::issue::ConfigDiagnostic>())
            .expect("unknown fields must carry ConfigDiagnostic");
        assert!(diag.0.contains(expected_key), "diag was: {}", diag.0);
    }

    let pac_engine_err =
        decode_toml("schema_version = 1\nactive_engine = \"SystemProxyPac\"\n").unwrap_err();
    assert_eq!(
        pac_engine_err.downcast_ref::<Issue>(),
        Some(&Issue::InvalidFields)
    );
    let pac_diag = pac_engine_err
        .chain()
        .find_map(|e| e.downcast_ref::<crate::issue::ConfigDiagnostic>())
        .expect("invalid fields must carry ConfigDiagnostic");
    assert!(
        pac_diag.0.contains("field: active_engine") && !pac_diag.0.contains("SystemProxyPac"),
        "diag was: {}",
        pac_diag.0
    );

    let future_err = decode_toml(&format!(
        "schema_version = {}\n",
        CURRENT_SCHEMA_VERSION + 1
    ))
    .unwrap_err();
    assert_eq!(
        future_err.downcast_ref::<Issue>(),
        Some(&Issue::FutureVersion)
    );
    let future_diag = future_err
        .chain()
        .find_map(|e| e.downcast_ref::<crate::issue::ConfigDiagnostic>())
        .expect("future version must carry ConfigDiagnostic");
    assert!(
        future_diag.0.contains("schema_version"),
        "diag was: {}",
        future_diag.0
    );
}

#[test]
fn flow_limit_defaults_for_old_files_and_rejects_out_of_range_values() {
    // Files written before the setting existed keep working with the default.
    let mut cfg = decode_toml(sample()).unwrap();
    assert_eq!(
        cfg.advanced_protection.max_concurrent_flows,
        crate::DEFAULT_FLOW_LIMIT
    );
    cfg.validate().unwrap();
    for bad in [0, 255, 65_537] {
        cfg.advanced_protection.max_concurrent_flows = bad;
        let err = cfg.validate().unwrap_err();
        assert_eq!(
            err.downcast_ref::<crate::issue::Issue>(),
            Some(&crate::issue::Issue::FlowLimit)
        );
    }
    for good in [256, 2048, 32_768, 65_536] {
        cfg.advanced_protection.max_concurrent_flows = good;
        cfg.validate().unwrap();
    }
}

#[test]
fn storage_read_rejects_symlinks_directories_and_unix_fifos() {
    let dir = tempdir().unwrap();
    let store = PersistenceStore::new(dir.path());
    let cfg_path = dir.path().join("config.toml");

    // Directory at config path is rejected.
    fs::create_dir(&cfg_path).unwrap();
    assert!(store.load_or_default().is_err());
    fs::remove_dir(&cfg_path).unwrap();

    // Symlink at config path is rejected without following.
    let target = dir.path().join("target.toml");
    fs::write(&target, sample()).unwrap();
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&target, &cfg_path).unwrap();
        assert!(store.load_or_default().is_err());
        fs::remove_file(&cfg_path).unwrap();

        // FIFO must be rejected immediately without blocking for a writer.
        if std::process::Command::new("mkfifo")
            .arg(&cfg_path)
            .status()
            .is_ok_and(|s| s.success())
        {
            assert!(store.load_or_default().is_err());
            fs::remove_file(&cfg_path).unwrap();
        }
    }
    #[cfg(windows)]
    {
        if std::os::windows::fs::symlink_file(&target, &cfg_path).is_ok() {
            assert!(store.load_or_default().is_err());
            fs::remove_file(&cfg_path).unwrap();
        }
    }
}

#[test]
fn node_bind_nic_rejects_empty_and_malformed_nic_sets() {
    use crate::issue::{Issue, Position};

    let mut cfg = decode_toml(sample()).unwrap();
    for good in ["eth0", "failover/eth0/eth1", "balance/a/b", "random/a/b"] {
        cfg.proxies[0].bind_nic_id = Some(good.into());
        cfg.validate().unwrap();
    }
    for bad in [
        "",
        "   ",
        " eth0 ",
        "failover/",
        "balance/",
        "random/",
        "failover//a",
        "failover/a//b",
        "failover/a/",
        "failover/1/2/3/4/5/6/7",
        "unknown/a/b",
    ] {
        cfg.proxies[0].bind_nic_id = Some(bad.into());
        let err = cfg.validate().unwrap_err();
        assert_eq!(
            err.downcast_ref::<Issue>(),
            Some(&Issue::ProxyInterface),
            "{bad:?}"
        );
        assert_eq!(
            err.downcast_ref::<Position>(),
            Some(&Position::Node(1)),
            "{bad:?}"
        );
    }
}

#[test]
fn node_dns_rejects_builtin_dns_self_loop_and_fake_ip_pools() {
    use crate::issue::{Issue, Position};

    let mut cfg = decode_toml(sample()).unwrap();
    cfg.dns_and_leak.server.enabled = true;
    cfg.dns_and_leak.server.listen_port = 5300;
    cfg.dns_and_leak.server.fake_ip_pool_v4 = "10.200.0.0/16".into();

    // Valid node DNS outside pool and not targeting listen_port succeeds.
    cfg.proxies[0].dns = vec![
        "1.1.1.1".into(),
        "127.0.0.1:5301".into(),
        "https://dns.example/dns-query".into(),
    ];
    cfg.validate().unwrap();

    // Pointing at built-in DNS listen_port on loopback (plain or DoH) is rejected as ProxyLoop.
    for looping in [
        "127.0.0.1:5300",
        "[::1]:5300",
        "[::ffff:127.0.0.1]:5300",
        "https://127.0.0.1:5300/dns-query",
        "https://[::1]:5300/dns-query",
        "https://localhost:5300/dns-query",
    ] {
        cfg.proxies[0].dns = vec![looping.into()];
        let err = cfg.validate().unwrap_err();
        assert_eq!(
            err.downcast_ref::<Issue>(),
            Some(&Issue::ProxyLoop),
            "{looping}"
        );
        assert_eq!(
            err.downcast_ref::<Position>(),
            Some(&Position::Node(1)),
            "{looping}"
        );
    }

    // Pointing into the configured IPv4 or IPv6 FakeIP pool is rejected.
    for fake in [
        "10.200.0.5",
        "10.200.1.9:5353",
        "[::ffff:10.200.0.5]:53",
        "https://10.200.0.5/dns-query",
        "fdfe:dcba:9876::5",
        "https://[fdfe:dcba:9876::5]/dns-query",
    ] {
        cfg.proxies[0].dns = vec![fake.into()];
        let err = cfg.validate().unwrap_err();
        assert_eq!(
            err.downcast_ref::<Issue>(),
            Some(&Issue::InvalidFields),
            "{fake}"
        );
        assert_eq!(
            err.downcast_ref::<Position>(),
            Some(&Position::Node(1)),
            "{fake}"
        );
    }
}
