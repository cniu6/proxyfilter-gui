use super::{ProfileLibrary, RoutingProfile, MAX_PROFILES, MAX_PROFILE_NAME_CHARS};
use crate::config::{decode_toml, AppConfig, MAX_PROFILE_BYTES};
use crate::exchange::{
    export_config_string, export_profile_string, import_profile_from_str, ExportFormat,
};
use crate::model::{
    EngineMode, ProxyNode, ProxyProtocol, RoutingRule, RuleAction, TransportProtocol,
};
use std::fs;
use tempfile::tempdir;

fn node(id: &str) -> ProxyNode {
    ProxyNode {
        ipsec_psk: None,
        id: id.to_string(),
        name: format!("node-{id}"),
        protocol: ProxyProtocol::Socks5,
        host: "192.0.2.10".to_string(),
        port: 1080,
        username: None,
        password: None,
        cipher: None,
        tls_skip_verify: false,
        tls_fragment: false,
        supports_udp: true,
        bind_nic_id: None,
        dns: Vec::new(),
        tags: vec![],
        latency_ms: None,
        healthy: false,
    }
}

fn rule(id: &str, action: RuleAction) -> RoutingRule {
    RoutingRule {
        id: id.to_string(),
        name: format!("rule-{id}"),
        enabled: true,
        priority: 100,
        processes: vec![],
        domains: vec![],
        cidrs: vec![],
        ports: vec![],
        protocol: TransportProtocol::Any,
        action,
        via_nic: None,
        nic_missing_policy: Default::default(),
        udp_action: None,
        udp_egress: None,
        match_any_host: false,
        group: None,
        tags: vec![],
        hit_count: 0,
    }
}

fn profile(name: &str) -> RoutingProfile {
    RoutingProfile {
        profile_version: 1,
        name: name.to_string(),
        proxies: vec![node("n1"), node("n2")],
        proxy_groups: Vec::new(),
        proxy_chains: Vec::new(),
        rules: vec![rule("r1", RuleAction::Proxy("n1".into()))],
        default_action: RuleAction::Direct,
        default_rule_enabled: true,
        default_rule_priority: None,
    }
}

fn library() -> (tempfile::TempDir, ProfileLibrary) {
    let dir = tempdir().unwrap();
    let library = ProfileLibrary::new(dir.path());
    (dir, library)
}

#[test]
fn create_load_roundtrip_preserves_routing_and_rule_extensions() {
    let (_dir, library) = library();
    let mut p = profile("工作");
    p.rules[0].domains = vec![".example.com".into()];
    p.rules[0].cidrs = vec!["10.0.0.0/8".into()];
    p.rules[0].match_any_host = true;
    p.rules[0].udp_action = Some(RuleAction::Block);
    p.rules[0].via_nic = Some("eth0".into());
    p.rules[0].hit_count = 7;
    let id = library.create("工作", &p).unwrap();
    assert!(id.starts_with("p-") && id.len() == 34);
    let loaded = library.load(&id).unwrap();
    assert_eq!(loaded.name, "工作");
    assert_eq!(loaded.proxies.len(), 2);
    assert_eq!(loaded.rules[0].action, RuleAction::Proxy("n1".into()));
    assert_eq!(loaded.rules[0].udp_action, Some(RuleAction::Block));
    assert_eq!(loaded.rules[0].via_nic.as_deref(), Some("eth0"));
    assert!(loaded.rules[0].match_any_host);
    // Runtime counters never persist into snapshots.
    assert_eq!(loaded.rules[0].hit_count, 0);
}

#[test]
fn names_are_trimmed_unique_bounded_and_controlless() {
    let (_dir, library) = library();
    let id = library.create("  工作  ", &profile("x")).unwrap();
    assert_eq!(library.load(&id).unwrap().name, "工作");
    let overlong = "x".repeat(MAX_PROFILE_NAME_CHARS + 1);
    for bad in ["", "   ", "a\nb", "a\tb", overlong.as_str()] {
        assert!(library.create(bad, &profile("y")).is_err(), "name {bad:?}");
    }
    // 48 characters is the boundary and must pass.
    let long = "名".repeat(MAX_PROFILE_NAME_CHARS);
    assert!(library.create(&long, &profile("w")).is_ok());
    // Uniqueness is case-insensitive across ASCII names too.
    library.create("Work", &profile("z")).unwrap();
    assert!(library.create("work", &profile("z")).is_err());
    assert!(library.create("WORK", &profile("z")).is_err());
}

#[test]
fn profile_ids_reject_traversal_separators_case_and_reserved_names() {
    let (_dir, library) = library();
    for bad in ["../x", "a/b", "a\\b", "C:\\x", ""] {
        assert!(library.delete(bad).is_err(), "id {bad:?}");
    }
    for bad in ["con", "lpt9", "UPPER", "-lead", &"a".repeat(41), "p-x.bak"] {
        assert!(library.load(bad).is_err(), "id {bad:?}");
        // Invalid canonical IDs stay deletable so error-listed files can go away.
        assert!(library.delete(bad).is_ok(), "id {bad:?}");
    }
}

#[test]
fn profile_count_is_capped() {
    let (_dir, library) = library();
    for i in 0..MAX_PROFILES {
        library
            .create(&format!("p{i:03}"), &profile("base"))
            .unwrap();
    }
    let error = library.create("overflow", &profile("base")).unwrap_err();
    assert!(format!("{error:#}").contains("上限"));
}

#[test]
fn oversized_corrupt_and_future_files_are_reported_not_fatal() {
    let (dir, library) = library();
    let profiles_dir = dir.path().join("profiles");
    fs::create_dir_all(&profiles_dir).unwrap();
    // Oversized file.
    fs::write(
        profiles_dir.join("p-00000000000000000000000000000001.toml"),
        vec![b'x'; MAX_PROFILE_BYTES + 1],
    )
    .unwrap();
    // Corrupt file.
    fs::write(
        profiles_dir.join("p-00000000000000000000000000000002.toml"),
        "this is not toml {{{",
    )
    .unwrap();
    // Future-version file.
    fs::write(
        profiles_dir.join("p-00000000000000000000000000000003.toml"),
        "profile_version = 99\nname = \"future\"\nproxies = []\nrules = []\ndefault_action = \"Direct\"\n",
    )
    .unwrap();
    // Unknown-field file.
    fs::write(
        profiles_dir.join("p-00000000000000000000000000000004.toml"),
        "profile_version = 1\nname = \"extra\"\nproxies = []\nrules = []\ndefault_action = \"Direct\"\nbogus = 1\n",
    )
    .unwrap();
    // Invalid-ID file is listed with an error and is deletable.
    fs::write(profiles_dir.join("BAD NAME.toml"), "x").unwrap();
    // A healthy profile keeps working alongside all of them.
    let good = library.create("健康", &profile("g")).unwrap();
    let infos = library.list().unwrap();
    assert_eq!(infos.len(), 6);
    let by_id = |id: &str| infos.iter().find(|i| i.id == id).unwrap();
    assert!(by_id(&good).error.is_none());
    assert!(by_id("p-00000000000000000000000000000001").error.is_some());
    assert!(by_id("p-00000000000000000000000000000002").error.is_some());
    assert!(by_id("p-00000000000000000000000000000003").error.is_some());
    assert!(by_id("p-00000000000000000000000000000004").error.is_some());
    assert!(by_id("BAD NAME").error.is_some());
    for id in [
        "p-00000000000000000000000000000001",
        "p-00000000000000000000000000000002",
        "p-00000000000000000000000000000003",
        "p-00000000000000000000000000000004",
    ] {
        assert!(library.load(id).is_err(), "id {id}");
    }
    library.delete("BAD NAME").unwrap();
    assert!(library.list().unwrap().iter().all(|i| i.id != "BAD NAME"));
    // .bak files and non-toml files never appear as profiles.
    fs::write(profiles_dir.join("notes.txt"), "x").unwrap();
    fs::write(profiles_dir.join(format!("{good}.toml.bak")), "x").unwrap();
    assert!(library.list().unwrap().iter().all(|i| i.id != "notes"));
}

#[test]
fn save_rotates_only_valid_previous_file_into_single_bak() {
    let (dir, library) = library();
    // create's `name` argument is the stored display name.
    let id = library.create("first", &profile("x")).unwrap();
    let second = profile("second");
    library.save(&id, &second).unwrap();
    let bak = fs::read_to_string(dir.path().join(format!("profiles/{id}.toml.bak"))).unwrap();
    assert!(bak.contains("first"));
    assert!(!bak.contains("second"));
    // Saving again replaces the single backup generation.
    let third = profile("third");
    library.save(&id, &third).unwrap();
    let bak = fs::read_to_string(dir.path().join(format!("profiles/{id}.toml.bak"))).unwrap();
    assert!(bak.contains("second"));
    // A corrupt current file does not earn a backup slot.
    let path = dir.path().join(format!("profiles/{id}.toml"));
    fs::write(&path, "corrupt {{{").unwrap();
    let good = library.load(&id).unwrap_err();
    assert!(format!("{good:#}").contains("损坏"));
    library.save(&id, &profile("fourth")).unwrap();
    let bak = fs::read_to_string(dir.path().join(format!("profiles/{id}.toml.bak"))).unwrap();
    assert!(bak.contains("second"), "corrupt file must not replace .bak");
    // save refuses to create a missing file; sync owns that path.
    library.delete(&id).unwrap();
    assert!(library.save(&id, &profile("x")).is_err());
}

#[test]
fn sync_keeps_stored_name_and_rebuilds_missing_files() {
    let (dir, library) = library();
    let id = library.create("存储名", &profile("x")).unwrap();
    let mut routing = profile("别的名字");
    routing.rules.clear();
    library.sync(&id, &routing).unwrap();
    let loaded = library.load(&id).unwrap();
    assert_eq!(loaded.name, "存储名");
    assert!(loaded.rules.is_empty());
    // Missing file is rebuilt under the id as its display name.
    fs::remove_file(dir.path().join(format!("profiles/{id}.toml"))).unwrap();
    library.sync(&id, &routing).unwrap();
    let loaded = library.load(&id).unwrap();
    assert_eq!(loaded.name, id);
    assert!(loaded.rules.is_empty());
    // A corrupt stored file falls back to the id for the rebuilt name.
    fs::write(dir.path().join(format!("profiles/{id}.toml")), "garbage").unwrap();
    library.sync(&id, &routing).unwrap();
    assert_eq!(library.load(&id).unwrap().name, id);
}

#[test]
fn rename_enforces_unique_bounded_names() {
    let (_dir, library) = library();
    let a = library.create("alpha", &profile("a")).unwrap();
    let b = library.create("beta", &profile("b")).unwrap();
    library.rename(&a, "Beta").unwrap_err();
    library.rename(&a, "gamma").unwrap();
    assert_eq!(library.load(&a).unwrap().name, "gamma");
    assert!(library.rename(&a, "").is_err());
    assert_eq!(library.load(&b).unwrap().name, "beta");
    assert_eq!(library.list().unwrap().len(), 2);
}

#[test]
fn directory_and_symlink_at_profile_path_are_rejected() {
    let (dir, library) = library();
    let profiles_dir = dir.path().join("profiles");
    fs::create_dir_all(&profiles_dir).unwrap();
    fs::create_dir(profiles_dir.join("p-dir0000000000000000000000000000.toml")).unwrap();
    // A directory squatting on the profile path cannot be written through.
    assert!(library
        .save("p-dir0000000000000000000000000000", &profile("x"))
        .is_err());
    // Oversized existing file must fail instead of bypassing version checks and overwriting.
    let huge_id = "p-000000000000000000000000000000ff";
    let huge_path = profiles_dir.join(format!("{huge_id}.toml"));
    fs::write(&huge_path, vec![b'x'; MAX_PROFILE_BYTES + 1]).unwrap();
    assert!(library.save(huge_id, &profile("x")).is_err());
    assert!(library.read_raw_bytes(huge_id).is_err());
    // Restoring raw bytes after a failed commit must never rotate the failed draft into `.bak`.
    let id = library.create("first", &profile("first")).unwrap();
    let first_bytes = library.read_raw_bytes(&id).unwrap().unwrap();
    library.save(&id, &profile("draft")).unwrap();
    let bak_before = fs::read_to_string(profiles_dir.join(format!("{id}.toml.bak"))).unwrap();
    library.restore_raw_bytes(&id, Some(&first_bytes)).unwrap();
    let restored = library.load(&id).unwrap();
    assert_eq!(restored.name, "first");
    let bak_after = fs::read_to_string(profiles_dir.join(format!("{id}.toml.bak"))).unwrap();
    assert_eq!(bak_after, bak_before);
    assert!(!bak_after.contains("draft"));
    // Symlinked profile files are refused on read and write.
    #[cfg(windows)]
    {
        let target = dir.path().join("elsewhere.toml");
        fs::write(&target, "x").unwrap();
        let link = profiles_dir.join("p-link000000000000000000000000000.toml");
        if std::os::windows::fs::symlink_file(&target, &link).is_ok() {
            assert!(library.load("p-link000000000000000000000000000").is_err());
            assert!(library
                .save("p-link000000000000000000000000000", &profile("x"))
                .is_err());
        }
    }
}

#[test]
fn with_routing_replaces_only_the_three_routing_fields() {
    let mut cfg = AppConfig {
        active_engine: EngineMode::Tun,
        mixed_listen_addr: "127.0.0.1:19001".to_string(),
        tun_mtu: 1400,
        default_action: RuleAction::Block,
        ..AppConfig::default()
    };
    cfg.active_profile = Some("p-00000000000000000000000000000009".to_string());
    let mut p = profile("snap");
    p.proxies[0].healthy = true;
    p.proxies[0].latency_ms = Some(5);
    p.rules[0].hit_count = 42;
    let merged = cfg.with_routing(&p);
    assert_eq!(merged.active_engine, EngineMode::Tun);
    assert_eq!(merged.mixed_listen_addr, "127.0.0.1:19001");
    assert_eq!(merged.tun_mtu, 1400);
    assert_eq!(
        merged.active_profile.as_deref(),
        Some("p-00000000000000000000000000000009")
    );
    assert_eq!(merged.proxies.len(), 2);
    assert_eq!(merged.rules.len(), 1);
    assert_eq!(merged.default_action, RuleAction::Direct);
    assert!(!merged.proxies[0].healthy);
    assert_eq!(merged.proxies[0].latency_ms, None);
    assert_eq!(merged.rules[0].hit_count, 0);
    // The source configuration is untouched.
    assert!(cfg.proxies.is_empty() && cfg.rules.is_empty());
    assert_eq!(cfg.default_action, RuleAction::Block);
}

#[test]
fn active_profile_roundtrips_on_disk_but_never_in_exports() {
    let id = "p-00000000000000000000000000000009";
    let mut cfg = AppConfig {
        active_profile: Some(id.to_string()),
        ..AppConfig::default()
    };
    // Native serialization keeps it for the local config file.
    let disk = toml::to_string_pretty(&cfg).unwrap();
    assert!(disk.contains("active_profile"));
    let loaded = decode_toml(&disk).unwrap();
    assert_eq!(loaded.active_profile.as_deref(), Some(id));
    // Shared exports strip it in every format.
    for format in [
        ExportFormat::Toml,
        ExportFormat::Json,
        ExportFormat::ProxifierPpx,
        ExportFormat::ClashYaml,
    ] {
        let text = export_config_string(&cfg, format).unwrap();
        assert!(!text.contains("active_profile"), "{format:?}");
    }
    // Importing any format leaves the result unbound from local profiles.
    for format in [ExportFormat::Toml, ExportFormat::Json] {
        let text = export_config_string(&cfg, format).unwrap();
        let back = crate::exchange::import_config_from_str(&text, format).unwrap();
        assert_eq!(back.active_profile, None);
    }
    // An invalid stored ID fails validation instead of being ignored.
    cfg.active_profile = Some("../evil".to_string());
    assert!(cfg.validate().is_err());
}

#[test]
fn profile_export_and_import_keep_only_routing() {
    let mut p = profile("导出");
    p.rules[0].via_nic = Some("eth0".into());
    let text = export_profile_string(&p, ExportFormat::Toml).unwrap();
    // The exported view is a whole config; local settings are defaults.
    let view = decode_toml(&text).unwrap();
    assert_eq!(
        view.mixed_listen_addr,
        AppConfig::default().mixed_listen_addr
    );
    assert_eq!(view.proxies.len(), 2);
    let imported = import_profile_from_str(&text, ExportFormat::Toml, "导入名").unwrap();
    assert!(imported.dropped_local_settings);
    assert_eq!(imported.profile.name, "导入名");
    assert_eq!(imported.profile.rules[0].via_nic.as_deref(), Some("eth0"));
    // Foreign formats import as routing-only snapshots without the warning flag.
    let clash = "mode: rule\nrules: ['MATCH,DIRECT']\n";
    let foreign = import_profile_from_str(clash, ExportFormat::ClashYaml, "外来").unwrap();
    assert!(!foreign.dropped_local_settings);
    assert_eq!(foreign.profile.default_action, RuleAction::Direct);
    assert_eq!(foreign.profile.name, "外来");
}

#[test]
fn delete_rejects_drive_prefix_and_save_refuses_future_version_overwrite() {
    let dir = tempfile::tempdir().unwrap();
    let lib = ProfileLibrary::new(dir.path());
    assert!(lib.delete("C:escape").is_err());
    assert!(lib.delete("name:stream").is_err());

    let id = "p-000000000000000000000000000000aa";
    let future_path = dir.path().join("profiles").join(format!("{id}.toml"));
    fs::create_dir_all(future_path.parent().unwrap()).unwrap();
    let future_toml = "profile_version = 99\nname = \"Future\"\ndefault_action = \"Direct\"\n";
    fs::write(&future_path, future_toml).unwrap();

    let local = profile("Local");
    assert!(lib.save(id, &local).is_err());
    assert!(lib.sync(id, &local).is_err());
    assert_eq!(fs::read_to_string(&future_path).unwrap(), future_toml);
}

#[test]
fn profile_debug_never_leaks_endpoints_or_ids() {
    let p = profile("secret-name");
    let text = format!("{p:?}");
    assert!(text.contains("RoutingProfile"));
    assert!(!text.contains("192.0.2.10"));
    assert!(!text.contains("n1"));
    assert!(text.contains('2'));
}

#[test]
fn unknown_field_and_zero_version_profiles_are_preserved_and_names_fold_unicode_and_whitespace() {
    let (dir, library) = library();
    let profiles_dir = dir.path().join("profiles");
    fs::create_dir_all(&profiles_dir).unwrap();

    // 1. profile_version = 0 must be rejected.
    let mut zero_ver = profile("zero");
    zero_ver.profile_version = 0;
    assert!(zero_ver.validate().is_err());
    assert!(super::decode_profile_toml(
        "profile_version = 0\nname = \"zero\"\nproxies = []\nrules = []\ndefault_action = \"Direct\"\n"
    )
    .is_err());

    // 2. Plaintext profile containing unknown fields must NOT be overwritten by save or sync.
    let unknown_id = "p-000000000000000000000000000000bb";
    let unknown_path = profiles_dir.join(format!("{unknown_id}.toml"));
    let unknown_toml = "profile_version = 2\nname = \"Extra\"\nproxies = []\nrules = []\ndefault_action = \"Direct\"\nfuture_flag = true\n";
    fs::write(&unknown_path, unknown_toml).unwrap();
    assert!(library.save(unknown_id, &profile("Local")).is_err());
    assert!(library.sync(unknown_id, &profile("Local")).is_err());
    assert_eq!(fs::read_to_string(&unknown_path).unwrap(), unknown_toml);

    // 3. Hand-edited untrimmed and non-ASCII profile names enforce case-insensitive uniqueness.
    let padded_id = "p-000000000000000000000000000000cc";
    let padded_toml = "profile_version = 2\nname = \"  Работа  \"\nproxies = []\nrules = []\ndefault_action = \"Direct\"\n";
    fs::write(profiles_dir.join(format!("{padded_id}.toml")), padded_toml).unwrap();
    assert!(library.name_in_use("работа").unwrap());
    assert!(library.create("работа", &profile("dup")).is_err());
    let other_id = library.create("Other", &profile("other")).unwrap();
    assert!(library.rename(&other_id, "работа").is_err());
}

#[test]
fn sync_refuses_to_recreate_primary_when_backup_is_from_future_version_or_has_unknown_fields() {
    let (dir, library) = library();
    let profiles_dir = dir.path().join("profiles");
    fs::create_dir_all(&profiles_dir).unwrap();

    let fut_id = "p-000000000000000000000000000000dd";
    fs::write(
        profiles_dir.join(format!("{fut_id}.toml.bak")),
        "profile_version = 99\nname = \"FutureBak\"\nproxies = []\nrules = []\ndefault_action = \"Direct\"\n",
    )
    .unwrap();
    assert!(library.sync(fut_id, &profile("Local")).is_err());
    assert!(!profiles_dir.join(format!("{fut_id}.toml")).exists());

    let unk_id = "p-000000000000000000000000000000ee";
    fs::write(
        profiles_dir.join(format!("{unk_id}.toml.bak")),
        "profile_version = 2\nname = \"UnknownBak\"\nproxies = []\nrules = []\ndefault_action = \"Direct\"\nnew_key = 1\n",
    )
    .unwrap();
    assert!(library.sync(unk_id, &profile("Local")).is_err());
    assert!(!profiles_dir.join(format!("{unk_id}.toml")).exists());
}
