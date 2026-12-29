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
fn a_fresh_profile_starts_tun_and_saved_choices_are_kept() {
    // New installs start with TUN, which listens on nothing,
    // and launch automatically unless the user turns auto-start off.
    let fresh = AppConfig::default();
    assert_eq!(fresh.active_engine, DEFAULT_ENGINE);
    assert_eq!(DEFAULT_ENGINE, EngineMode::Tun);
    assert!(fresh.auto_start_listener);
    assert!(fresh.auto_elevate);
    // A profile that does not name a mode or startup flags gets the same defaults.
    let unnamed = decode_json(r#"{"default_action":"Block"}"#).unwrap();
    assert_eq!(unnamed.active_engine, EngineMode::Tun);
    assert!(unnamed.auto_start_listener);
    assert!(unnamed.auto_elevate);
    // Explicit choices saved by the user are never replaced by defaults.
    let off = decode_toml("auto_start_listener = false\nauto_elevate = false\n").unwrap();
    assert!(!off.auto_start_listener);
    assert!(!off.auto_elevate);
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

    for retired in ["SystemProxyPac", "WfpCalloutRedirect", "ProcessHook"] {
        let err = decode_toml(&format!(
            "schema_version = 1\nactive_engine = \"{retired}\"\n"
        ))
        .unwrap_err();
        assert_eq!(
            err.downcast_ref::<Issue>(),
            Some(&Issue::InvalidFields),
            "{retired}"
        );
        let diag = err
            .chain()
            .find_map(|e| e.downcast_ref::<crate::issue::ConfigDiagnostic>())
            .expect("invalid fields must carry ConfigDiagnostic");
        assert!(
            diag.0.contains("field: active_engine") && !diag.0.contains(retired),
            "{retired}: diag was: {}",
            diag.0
        );
    }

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
fn nic_bindings_and_node_dns_reject_malformed_sets_fake_ip_and_dns_loops() {
    let base = decode_toml(sample()).unwrap();

    // Valid multi-NIC set is allowed on outbound bindings (rule, node, group, port outbound).
    let mut ok_set = base.clone();
    ok_set.proxies[0].bind_nic_id = Some("failover/eth0/eth1".into());
    ok_set.rules[0].action = RuleAction::DirectNic("balance/eth0/eth1".into());
    ok_set.validate().unwrap();

    // Malformed empty/slash NIC sets must be rejected everywhere.
    for bad_nic in [
        "failover/",
        "balance/",
        "random/",
        "failover/eth0/",
        "failover//eth0",
        "eth0/eth1",
        "failover/a/b/c/d/e/f/g",
    ] {
        let mut bad_rule = base.clone();
        bad_rule.rules[0].action = RuleAction::DirectNic(bad_nic.into());
        assert!(bad_rule.validate().is_err(), "rule DirectNic {bad_nic:?}");

        let mut bad_via = base.clone();
        bad_via.rules[0].action = RuleAction::Proxy("mine".into());
        bad_via.rules[0].via_nic = Some(bad_nic.into());
        assert!(bad_via.validate().is_err(), "rule via_nic {bad_nic:?}");

        let mut bad_node = base.clone();
        bad_node.proxies[0].bind_nic_id = Some(bad_nic.into());
        assert!(bad_node.validate().is_err(), "node bind_nic_id {bad_nic:?}");

        let mut bad_group = base.clone();
        bad_group.proxy_groups.push(crate::ProxyGroup {
            id: "g1".into(),
            name: "g1".into(),
            members: vec!["mine".into()],
            bind_nic_id: Some(bad_nic.into()),
            ..Default::default()
        });
        assert!(
            bad_group.validate().is_err(),
            "group bind_nic_id {bad_nic:?}"
        );
    }

    // ProxyPort::listen_nic_id binds a single inbound interface and must reject multi-NIC sets.
    let mut bad_listen = base.clone();
    bad_listen.schema_version = CURRENT_SCHEMA_VERSION;
    bad_listen.proxy_ports.push(crate::ProxyPort {
        id: "lan".into(),
        name: "LAN".into(),
        listen_addr: "192.0.2.10:9090".into(),
        listen_nic_id: Some("failover/eth0/eth1".into()),
        allowed_clients: vec!["192.0.2.20".into()],
        follow_rules: true,
        ..Default::default()
    });
    assert!(bad_listen.validate().is_err());

    // node.dns must reject FakeIP pool addresses and built-in DNS listener self-loops.
    let mut dns_cfg = base.clone();
    dns_cfg.dns_and_leak.server.listen_port = 5353;
    for bad_dns in [
        "198.18.0.5",
        "https://198.18.0.5/dns-query",
        "fdfe:dcba:9876::5",
        "127.0.0.1:5353",
        "[::1]:5353",
        "https://127.0.0.1:5353/dns-query",
        "https://localhost:5353/dns-query",
    ] {
        dns_cfg.proxies[0].dns = vec![bad_dns.into()];
        assert!(dns_cfg.validate().is_err(), "node.dns {bad_dns:?}");
    }
}

#[test]
fn a_file_saved_with_the_retired_nic_mode_moves_to_another_engine() {
    let expected = if cfg!(target_os = "linux") {
        EngineMode::NftRedirect
    } else if cfg!(all(windows, not(target_arch = "aarch64"))) {
        EngineMode::WinDivert
    } else {
        EngineMode::Tun
    };
    let raw = "schema_version = 6\nactive_engine = 'DirectNic'\nindependent_nic_path = true\n";
    let cfg = crate::config::native::decode_toml(raw).unwrap();
    assert_eq!(cfg.active_engine, expected);
    let saved = toml::to_string(&cfg).unwrap();
    assert!(!saved.contains("DirectNic") && !saved.contains("independent_nic_path"));
}
