//! Profile snapshots: switch staging, write-through, failure and shutdown paths.

use super::*;
use proxyfilter_core::{
    ProfileLibrary, ProxyNode, ProxyProtocol, RoutingRule, TransportProtocol, MAX_PROFILES,
};
use std::thread;
use std::time::Duration;

const DEADLINE: Duration = Duration::from_secs(8);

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

fn proxied_rule(id: &str, node: &str) -> RoutingRule {
    RoutingRule {
        id: id.to_string(),
        name: format!("rule-{id}"),
        enabled: true,
        priority: 100,
        processes: vec![],
        domains: vec![".example.com".into()],
        cidrs: vec![],
        ports: vec![],
        protocol: TransportProtocol::Any,
        action: RuleAction::Proxy(node.to_string()),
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

/// Routing worth snapshotting: one node, one rule, non-default fallback.
fn routing_cfg(cfg: &mut AppConfig) {
    cfg.proxies.push(node("n1"));
    cfg.rules.push(proxied_rule("r1", "n1"));
    cfg.default_action = RuleAction::Direct;
}

#[test]
fn switch_replaces_routing_keeps_local_and_stages_previous_profile() {
    let (dir, core, addr) = fixture();
    let library = ProfileLibrary::new(dir.path());
    let mut cfg = core.config.read().clone();
    routing_cfg(&mut cfg);
    cfg.tun_mtu = 1400;
    cfg.auto_start_listener = true;
    core.apply_config(cfg).unwrap();
    let first = core.save_profile_as("first").unwrap();
    assert_eq!(core.active_profile().as_deref(), Some(first.as_str()));
    // Diverge the live routing; write-through mirrors it into `first`.
    let mut cfg = core.config.read().clone();
    cfg.default_action = RuleAction::Block;
    cfg.rules.clear();
    core.apply_config(cfg).unwrap();
    // A second, different snapshot that is not active.
    let mut other = AppConfig::default().routing_profile("second");
    other.proxies = vec![node("n9")];
    other.rules = vec![proxied_rule("r9", "n9")];
    other.default_action = RuleAction::Block;
    let second = core.import_profile("second", other).unwrap();
    let version = core.rule_engine.version();
    let report = core.switch_profile(&second).unwrap();
    assert!(report.backup_name.is_none());
    assert_eq!(core.active_profile().as_deref(), Some(second.as_str()));
    let live = core.config.read().clone();
    assert_eq!(live.rules.len(), 1);
    assert_eq!(live.rules[0].id, "r9");
    assert_eq!(live.default_action, RuleAction::Block);
    // Local settings survive the switch untouched.
    assert_eq!(live.mixed_listen_addr, addr.to_string());
    assert_eq!(live.tun_mtu, 1400);
    assert!(live.auto_start_listener);
    assert_eq!(
        live.active_engine,
        proxyfilter_core::EngineMode::MixedInbound
    );
    assert!(core.rule_engine.version() > version);
    // The previous profile file holds exactly the routing we left.
    let staged = library.load(&first).unwrap();
    assert_eq!(staged.rules.len(), 0);
    assert_eq!(staged.default_action, RuleAction::Block);
    assert_eq!(staged.name, "first");
    // Switching to the already-active profile is a no-op.
    let revision = core.config_revision();
    let again = core.switch_profile(&second).unwrap();
    assert!(again.backup_name.is_none());
    assert_eq!(core.config_revision(), revision);
}

#[test]
fn switch_to_same_id_and_missing_targets_are_rejected() {
    let (dir, core, _) = fixture();
    let library = ProfileLibrary::new(dir.path());
    let id = core
        .import_profile("only", AppConfig::default().routing_profile("only"))
        .unwrap();
    assert!(library.load(&id).is_ok());
    assert!(core
        .switch_profile("p-doesnotexist0000000000000000")
        .is_err());
    assert!(core.switch_profile("../escape").is_err());
    let revision = core.config_revision();
    assert!(core.switch_profile(&id).is_ok());
    assert_eq!(core.active_profile().as_deref(), Some(id.as_str()));
    assert!(core.switch_profile(&id).is_ok());
    assert_eq!(core.config_revision(), revision + 1);
}

#[test]
fn unarchived_routing_gets_timestamped_backup_unless_pure_default() {
    let (_dir, core, _) = fixture();
    // The fixture ships a non-default fallback (Block) with no nodes or rules,
    // which still counts as unarchived routing and earns a backup.
    let id = core
        .import_profile("target", AppConfig::default().routing_profile("target"))
        .unwrap();
    let report = core.switch_profile(&id).unwrap();
    let name = report.backup_name.expect("backup expected");
    assert!(name.starts_with("切换前备份"));
    let infos = core.list_profiles().unwrap();
    assert!(infos.iter().any(|i| i.name == name && i.error.is_none()));
    // Now live routing is the imported default (Direct, empty): switching to a
    // third profile must not create another backup.
    let third = core
        .import_profile("third", AppConfig::default().routing_profile("third"))
        .unwrap();
    let report = core.switch_profile(&third).unwrap();
    assert!(report.backup_name.is_none());
    assert_eq!(core.list_profiles().unwrap().len(), 3);
}

#[test]
fn backup_creation_failure_cancels_switch_without_touching_live_state() {
    let (dir, core, _) = fixture();
    for i in 0..MAX_PROFILES {
        core.import_profile(
            &format!("fill{i:03}"),
            AppConfig::default().routing_profile("fill"),
        )
        .unwrap();
    }
    // Hand-place one more valid profile file beyond the API cap so a switch
    // target exists while the automatic backup can no longer be created.
    let profiles_dir = dir.path().join("profiles");
    let extra = AppConfig::default().routing_profile("extra");
    fs::write(
        profiles_dir.join("p-extra0000000000000000000000000001.toml"),
        toml::to_string(&extra).unwrap(),
    )
    .unwrap();
    let revision = core.config_revision();
    let error = core
        .switch_profile("p-extra0000000000000000000000000001")
        .unwrap_err();
    assert!(format!("{error:#}").contains("上限"));
    assert_eq!(core.config_revision(), revision);
    assert_eq!(core.active_profile(), None);
}

#[test]
fn corrupt_or_dangling_target_fails_before_any_side_effect() {
    let (dir, core, _) = fixture();
    let revision = core.config_revision();
    let file = dir.path().join("config.toml");
    let original = fs::read(&file).unwrap();
    // A profile whose rule references a node that does not exist.
    let profiles_dir = dir.path().join("profiles");
    fs::create_dir_all(&profiles_dir).unwrap();
    let mut bad = AppConfig::default().routing_profile("dangling");
    bad.rules = vec![proxied_rule("rd", "ghost")];
    fs::write(
        profiles_dir.join("p-dangling000000000000000000000001.toml"),
        toml::to_string(&bad).unwrap(),
    )
    .unwrap();
    assert!(core
        .switch_profile("p-dangling000000000000000000000001")
        .is_err());
    // A corrupt file fails the same way.
    fs::write(
        profiles_dir.join("p-corrupt0000000000000000000000002.toml"),
        "garbage {{{",
    )
    .unwrap();
    assert!(core
        .switch_profile("p-corrupt0000000000000000000000002")
        .is_err());
    assert_eq!(core.config_revision(), revision);
    assert_eq!(fs::read(&file).unwrap(), original);
    assert_eq!(core.active_profile(), None);
}

#[test]
fn failed_commit_rolls_back_and_keeps_active_profile_pointer() {
    let (dir, core, _) = fixture();
    let mut cfg = core.config.read().clone();
    routing_cfg(&mut cfg);
    core.apply_config(cfg).unwrap();
    let first = core.save_profile_as("first").unwrap();
    let second = core
        .import_profile("second", AppConfig::default().routing_profile("second"))
        .unwrap();
    // Make the durable write fail inside commit, after staging succeeded.
    // Earlier commits already rotated a real .bak file, so replace it.
    let bak = dir.path().join("config.toml.bak");
    fs::remove_file(&bak).unwrap();
    fs::create_dir(&bak).unwrap();
    let error = core.switch_profile(&second).unwrap_err();
    assert!(format!("{error:#}").contains("保存"));
    // Live config and the active pointer are exactly as before the attempt.
    assert_eq!(core.active_profile().as_deref(), Some(first.as_str()));
    let live = core.config.read().clone();
    assert_eq!(live.rules.len(), 1);
    assert_eq!(live.rules[0].id, "r1");
    // The staged previous profile is still intact and loadable.
    assert!(ProfileLibrary::new(dir.path()).load(&first).is_ok());
    fs::remove_dir(dir.path().join("config.toml.bak")).unwrap();
    assert!(core.switch_profile(&second).is_ok());
    assert_eq!(core.active_profile().as_deref(), Some(second.as_str()));
}

#[test]
fn concurrent_command_during_switch_is_rejected_busy() {
    let (dir, core, _) = fixture();
    let id = core
        .import_profile("target", AppConfig::default().routing_profile("target"))
        .unwrap();
    let (entered_tx, entered_rx) = std::sync::mpsc::channel();
    let (resume_tx, resume_rx) = std::sync::mpsc::channel();
    let saves = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let count = Arc::clone(&saves);
    *core.lifecycle.before_save.lock() = Some(Box::new(move || {
        if count.fetch_add(1, Ordering::Relaxed) == 0 {
            entered_tx.send(()).unwrap();
            resume_rx.recv_timeout(DEADLINE).unwrap();
        }
    }));
    let worker_core = Arc::clone(&core);
    let worker_id = id.clone();
    let handle = thread::spawn(move || worker_core.switch_profile(&worker_id));
    entered_rx.recv_timeout(DEADLINE).unwrap();
    // The switch holds the command slot; any other command is refused.
    let mut cfg = core.config.read().clone();
    cfg.default_action = RuleAction::Direct;
    let error = core.apply_config(cfg).unwrap_err();
    assert!(format!("{error:#}").contains("已有操作"));
    resume_tx.send(()).unwrap();
    handle.join().unwrap().unwrap();
    assert_eq!(core.active_profile().as_deref(), Some(id.as_str()));
    let _ = dir;
}

#[test]
fn delete_refuses_active_profile_but_allows_others() {
    let (dir, core, _) = fixture();
    let active = core
        .import_profile("active", AppConfig::default().routing_profile("active"))
        .unwrap();
    let other = core
        .import_profile("other", AppConfig::default().routing_profile("other"))
        .unwrap();
    let third = core
        .import_profile("third", AppConfig::default().routing_profile("third"))
        .unwrap();
    core.switch_profile(&active).unwrap();
    let error = core.delete_profile(&active).unwrap_err();
    assert!(format!("{error:#}").contains("当前使用"));
    core.delete_profile(&other).unwrap();
    assert!(core.list_profiles().unwrap().iter().all(|i| i.id != other));
    // Switching away frees the profile for deletion again.
    core.switch_profile(&third).unwrap();
    core.delete_profile(&active).unwrap();
    assert!(core.list_profiles().unwrap().iter().all(|i| i.id != active));
    let _ = dir;
}

#[test]
fn duplicate_active_profile_copies_running_state_not_disk() {
    let (dir, core, _) = fixture();
    let mut cfg = core.config.read().clone();
    routing_cfg(&mut cfg);
    core.apply_config(cfg).unwrap();
    let active = core.save_profile_as("live").unwrap();
    // Diverge on disk only: write a different-but-valid snapshot by hand.
    let library = ProfileLibrary::new(dir.path());
    let mut stale = AppConfig::default().routing_profile("stale");
    stale.rules = vec![];
    fs::write(
        dir.path().join(format!("profiles/{active}.toml")),
        toml::to_string(&stale).unwrap(),
    )
    .unwrap();
    // The active profile still loads? No — we corrupted it; duplicate must use
    // the running config and therefore still succeed.
    let copy = core.duplicate_profile(&active, "copy").unwrap();
    let loaded = library.load(&copy).unwrap();
    assert_eq!(loaded.rules.len(), 1);
    assert_eq!(loaded.rules[0].id, "r1");
    assert_eq!(loaded.name, "copy");
}

#[test]
fn write_through_mirrors_committed_routing_and_reports_failures() {
    let (dir, core, _) = fixture();
    let mut cfg = core.config.read().clone();
    routing_cfg(&mut cfg);
    core.apply_config(cfg).unwrap();
    let id = core.save_profile_as("mirrored").unwrap();
    // A later commit rewrites the profile file without any explicit save.
    let mut cfg = core.config.read().clone();
    cfg.rules.clear();
    cfg.default_action = RuleAction::Block;
    core.apply_config(cfg).unwrap();
    let on_disk = ProfileLibrary::new(dir.path()).load(&id).unwrap();
    assert!(on_disk.rules.is_empty());
    assert_eq!(on_disk.default_action, RuleAction::Block);
    assert_eq!(on_disk.name, "mirrored");
    // Break the profiles directory: commits still succeed, the failure is
    // visible in diagnostics, and a healthy commit clears it again.
    let profiles = dir.path().join("profiles");
    fs::remove_dir_all(&profiles).unwrap();
    fs::write(&profiles, "occupied").unwrap();
    let mut cfg = core.config.read().clone();
    cfg.default_action = RuleAction::Direct;
    core.apply_config(cfg).unwrap();
    for (locale, expected) in [
        (crate::i18n::Locale::Zh, "档案同步失败"),
        (crate::i18n::Locale::En, "out of sync"),
    ] {
        crate::i18n::with_locale(locale, || {
            let notice = core.diagnostic().unwrap();
            assert!(notice.contains(expected) && notice.contains("PF1031"));
            assert!(!notice.contains(&dir.path().display().to_string()));
        });
    }
    fs::remove_file(&profiles).unwrap();
    let mut cfg = core.config.read().clone();
    cfg.default_action = RuleAction::Block;
    core.apply_config(cfg).unwrap();
    assert!(!core.diagnostic().unwrap_or_default().contains("PF1031"));
    // The file was rebuilt by the successful write-through.
    assert!(ProfileLibrary::new(dir.path()).load(&id).is_ok());
}

#[test]
fn import_and_read_apis_do_not_touch_live_state() {
    let (dir, core, _) = fixture();
    let revision = core.config_revision();
    let rules = core.config.read().rules.len();
    let profile = AppConfig::default().routing_profile("imported");
    let id = core.import_profile("imported", profile).unwrap();
    assert_eq!(core.config_revision(), revision);
    assert_eq!(core.config.read().rules.len(), rules);
    assert_eq!(core.active_profile(), None);
    assert!(core.list_profiles().unwrap().iter().any(|i| i.id == id));
    core.rename_profile(&id, "renamed").unwrap();
    assert!(core
        .list_profiles()
        .unwrap()
        .iter()
        .any(|i| i.name == "renamed"));
    let text = core
        .export_profile(&id, proxyfilter_core::ExportFormat::Toml)
        .unwrap();
    assert!(text.contains("default_action"));
    assert!(!text.contains("active_profile"));
    let _ = dir;
}

#[test]
fn failed_save_profile_as_leaves_no_orphan_profile() {
    let (dir, core, _) = fixture();
    let mut cfg = core.config.read().clone();
    routing_cfg(&mut cfg);
    core.apply_config(cfg).unwrap();
    // Force the commit's durable write to fail after the profile is created.
    let bak = dir.path().join("config.toml.bak");
    fs::remove_file(&bak).unwrap();
    fs::create_dir(&bak).unwrap();
    let file = dir.path().join("config.toml");
    let original = fs::read(&file).unwrap();
    let error = core.save_profile_as("doomed").unwrap_err();
    assert!(format!("{error:#}").contains("保存"));
    assert!(core.list_profiles().unwrap().is_empty());
    assert_eq!(core.active_profile(), None);
    assert_eq!(fs::read(&file).unwrap(), original);
    fs::remove_dir(&bak).unwrap();
    // With storage healthy the same name saves normally.
    let id = core.save_profile_as("doomed").unwrap();
    assert!(core.list_profiles().unwrap().iter().any(|i| i.id == id));
    assert_eq!(core.active_profile().as_deref(), Some(id.as_str()));
}

#[test]
fn failed_save_profile_toml_preserves_active_profile_file_on_disk() {
    let (dir, core, _) = fixture();
    let mut cfg = core.config.read().clone();
    routing_cfg(&mut cfg);
    core.apply_config(cfg).unwrap();
    let id = core.save_profile_as("active-one").unwrap();
    let before = core.read_profile_toml(Some(&id)).unwrap();

    // Force live config commit to fail on disk write.
    let bak = dir.path().join("config.toml.bak");
    let _ = fs::remove_file(&bak);
    fs::create_dir(&bak).unwrap();
    let next_toml = "profile_version = 2\nname = \"active-one\"\ndefault_action = \"Block\"\n";
    assert!(core.save_profile_toml(&id, next_toml).is_err());
    // Active profile file on disk must be rolled back to its previous contents.
    assert_eq!(core.read_profile_toml(Some(&id)).unwrap(), before);
    fs::remove_dir(&bak).unwrap();
}

#[test]
fn profile_apis_fail_after_shutdown() {
    let (_dir, core, _) = fixture();
    core.shutdown().unwrap();
    assert!(core.list_profiles().is_err());
    assert!(core.rename_profile("x", "y").is_err());
    assert!(core
        .import_profile("x", AppConfig::default().routing_profile("x"))
        .is_err());
    assert!(core.delete_profile("x").is_err());
    assert!(core.save_profile_as("x").is_err());
    assert!(core.switch_profile("x").is_err());
    assert!(core.duplicate_profile("x", "y").is_err());
    assert!(core
        .export_profile("x", proxyfilter_core::ExportFormat::Toml)
        .is_err());
    assert_eq!(core.active_profile(), None);
}

#[test]
fn unarchived_disabled_default_rule_earns_pre_switch_backup() {
    let (dir, core, _) = fixture();
    let library = ProfileLibrary::new(dir.path());
    let mut cfg = core.config.read().clone();
    cfg.default_action = RuleAction::Direct;
    cfg.default_rule_enabled = false;
    core.apply_config(cfg).unwrap();
    assert_eq!(core.active_profile(), None);

    let target = core
        .import_profile("target", AppConfig::default().routing_profile("target"))
        .unwrap();
    let report = core.switch_profile(&target).unwrap();
    let backup_name = report
        .backup_name
        .expect("disabled default rule must be backed up before switching");
    let backup_info = core
        .list_profiles()
        .unwrap()
        .into_iter()
        .find(|i| i.name == backup_name)
        .unwrap();
    assert!(!library.load(&backup_info.id).unwrap().default_rule_enabled);
}
