mod command_races;
mod commands;
mod preferences;
mod probes;
mod profiles;
mod rollback;

use super::*;
use proxyfilter_core::{EngineMode, RuleAction};
use std::net::{SocketAddr, TcpListener};
use tempfile::TempDir;

fn reserve() -> TcpListener {
    TcpListener::bind("127.0.0.1:0").unwrap()
}

fn free_addr() -> SocketAddr {
    reserve().local_addr().unwrap()
}

fn profile(addr: SocketAddr) -> TempDir {
    let dir = tempfile::tempdir().unwrap();
    // These tests drive the loopback listener, which is opt-in; a fresh
    // profile starts with TUN and opens no port.
    let cfg = AppConfig {
        active_engine: EngineMode::MixedInbound,
        mixed_listen_addr: addr.to_string(),
        default_action: RuleAction::Block,
        ..Default::default()
    };
    PersistenceStore::new(dir.path()).save_config(&cfg).unwrap();
    dir
}

fn fixture() -> (TempDir, Arc<UnifiedCore>, SocketAddr) {
    // Binding an ephemeral port requires releasing the reservation first.
    // Another parallel test can win that gap, especially on Windows CI, so
    // retry independent candidates rather than synchronizing the whole suite.
    let mut diagnostic = None;
    for _ in 0..16 {
        let addr = free_addr();
        let dir = profile(addr);
        let core = UnifiedCore::boot(dir.path().to_owned()).unwrap();
        if core.engine_status() == EngineStatus::Running {
            return (dir, core, addr);
        }
        diagnostic = core.diagnostic();
    }
    panic!("fixture listener did not start after 16 attempts: {diagnostic:?}");
}

#[test]
fn rejects_bad_profile_stub_and_bind_without_replacing_engine_or_file() {
    let (dir, core, addr) = fixture();
    let occupied = reserve();
    let file = dir.path().join("config.toml");
    let original = fs::read(&file).unwrap();
    let engine = Arc::clone(&core.lifecycle.active_engine.read());
    let version = core.rule_engine.version();
    let revision = core.config_revision();
    // A stub on every platform; TUN would really start (and change routes) when
    // the tests run as root on Linux.
    assert!(core.switch_engine(EngineMode::WfpCalloutRedirect).is_err());
    for listen in [
        "0.0.0.0:8080".to_owned(),
        occupied.local_addr().unwrap().to_string(),
    ] {
        let mut cfg = core.config.read().clone();
        cfg.mixed_listen_addr = listen;
        cfg.default_action = RuleAction::Direct;
        assert!(core.apply_config(cfg).is_err());
        assert_eq!(core.config.read().mixed_listen_addr, addr.to_string());
        assert_eq!(core.rule_engine.version(), version);
        assert_eq!(core.config_revision(), revision);
        assert_eq!(fs::read(&file).unwrap(), original);
        assert!(Arc::ptr_eq(&engine, &core.lifecycle.active_engine.read()));
        assert_eq!(engine.status(), EngineStatus::Running);
        assert!(TcpListener::bind(addr).is_err());
    }
}

#[test]
fn failed_disk_write_releases_reservation_and_keeps_committed_listener() {
    let (dir, core, addr) = fixture();
    let file = dir.path().join("config.toml");
    let original = fs::read(&file).unwrap();
    fs::create_dir(dir.path().join("config.toml.bak")).unwrap();
    let target = free_addr();
    let mut cfg = core.config.read().clone();
    cfg.mixed_listen_addr = target.to_string();
    let error = core.apply_config(cfg).unwrap_err();
    assert!(error.to_string().contains("保存"));
    assert_eq!(fs::read(&file).unwrap(), original);
    assert_eq!(core.config.read().mixed_listen_addr, addr.to_string());
    assert!(TcpListener::bind(addr).is_err());
    assert!(TcpListener::bind(target).is_ok());
}

#[test]
fn hot_reload_rebind_stop_and_explicit_restart_follow_actual_listener() {
    let (dir, core, addr) = fixture();
    let engine = Arc::clone(&core.lifecycle.active_engine.read());
    let mut cfg = core.config.read().clone();
    cfg.default_action = RuleAction::Direct;
    cfg.mixed_listen_addr = format!("localhost:{}", addr.port());
    let previous = core.rule_engine.version();
    assert!(core.apply_config(cfg.clone()).unwrap() > previous);
    assert!(Arc::ptr_eq(&engine, &core.lifecycle.active_engine.read()));
    let next = free_addr();
    cfg.mixed_listen_addr = next.to_string();
    core.apply_config(cfg.clone()).unwrap();
    assert_eq!(engine.status(), EngineStatus::Stopped);
    assert!(TcpListener::bind(addr).is_ok());
    assert!(TcpListener::bind(next).is_err());
    assert_eq!(
        PersistenceStore::new(dir.path())
            .load_or_default()
            .unwrap()
            .mixed_listen_addr,
        next.to_string()
    );
    let before_stop = core.config_revision();
    core.stop_engine().unwrap();
    core.stop_engine().unwrap();
    assert_eq!(core.config_revision(), before_stop);
    cfg.default_action = RuleAction::Block;
    core.apply_config(cfg).unwrap();
    assert_eq!(core.engine_status(), EngineStatus::Stopped);
    assert!(TcpListener::bind(next).is_ok());
    core.start_engine().unwrap();
    core.start_engine().unwrap();
    assert_eq!(core.config_revision(), before_stop + 1);
    assert!(TcpListener::bind(next).is_err());
    core.shutdown().unwrap();
    core.shutdown().unwrap();
    assert!(core.start_engine().is_err());
    assert!(TcpListener::bind(next).is_ok());
}

#[test]
fn startup_failure_is_visible_repairable_and_never_falls_back() {
    let occupied = reserve();
    let dir = profile(occupied.local_addr().unwrap());
    let core = UnifiedCore::boot(dir.path().to_owned()).unwrap();
    assert_eq!(core.engine_status(), EngineStatus::Stopped);
    assert!(core.diagnostic().unwrap().contains("启动监听失败"));
    assert!(core.wait_for_exit(None).is_err());
    let mut cfg = core.config.read().clone();
    cfg.mixed_listen_addr = free_addr().to_string();
    core.apply_config(cfg).unwrap();
    assert_eq!(core.engine_status(), EngineStatus::Running);
    assert!(core.diagnostic().is_none());
}

#[test]
fn corrupt_storage_is_preserved_and_never_silently_defaulted() {
    for name in ["config.toml", "usage_ledger.json"] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(name);
        fs::write(&path, b"{broken").unwrap();
        assert!(UnifiedCore::boot(dir.path().to_owned()).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"{broken");
    }
}

#[test]
fn dropping_last_owner_flushes_usage_unlocks_storage_and_stops_engine() {
    let (dir, core, addr) = fixture();
    assert!(UnifiedCore::boot(dir.path().to_owned()).is_err());
    core.telemetry.add_live_bytes(31, 73);
    let weak = Arc::downgrade(&core);
    drop(core);
    assert!(weak.upgrade().is_none());
    assert!(TcpListener::bind(addr).is_ok());
    let next = UnifiedCore::boot(dir.path().to_owned()).unwrap();
    next.telemetry.add_live_bytes(7, 9);
    next.shutdown().unwrap();
    let usage = PersistenceStore::new(dir.path()).load_ledger().unwrap();
    assert_eq!(usage.unclassified_up_bytes, 38);
    assert_eq!(usage.unclassified_down_bytes, 82);
}

#[test]
fn failed_start_and_idle_shutdown_leave_legacy_ledger_and_backup_untouched() {
    let socket = reserve();
    let dir = profile(socket.local_addr().unwrap());
    let path = dir.path().join("usage_ledger.json");
    let backup = dir.path().join("usage_ledger.json.bak");
    let primary = br#"{"per_app_up_bytes":{"first":7}}"#;
    let earlier = br#"{"per_app_up_bytes":{"earlier":2}}"#;
    fs::write(&path, primary).unwrap();
    fs::write(&backup, earlier).unwrap();
    let core = UnifiedCore::boot(dir.path().to_owned()).unwrap();
    assert_eq!(core.engine_status(), EngineStatus::Stopped);
    core.flush_ledger().unwrap();
    core.shutdown().unwrap();
    assert_eq!(fs::read(&path).unwrap(), primary);
    assert_eq!(fs::read(&backup).unwrap(), earlier);
    drop(socket);
    let core = UnifiedCore::boot(dir.path().to_owned()).unwrap();
    assert_eq!(core.engine_status(), EngineStatus::Running);
    assert_eq!(core.telemetry.snapshot(0).total_up_bytes, 7);
    core.shutdown().unwrap();
    assert_eq!(fs::read(&path).unwrap(), primary);
    assert_eq!(fs::read(&backup).unwrap(), earlier);
}

#[test]
fn failed_final_write_is_visible_and_can_be_retried_exclusively() {
    let (dir, core, addr) = fixture();
    let ledger = dir.path().join("usage_ledger.json");
    fs::create_dir(&ledger).unwrap();
    core.telemetry.add_live_bytes(4, 8);
    assert!(core.shutdown().is_err());
    assert!(core.diagnostic().unwrap().contains("用量保存失败"));
    assert_eq!(core.command_state(), CommandState::Closing);
    assert!(core
        .try_submit(AppCommand::Start, core.config_revision())
        .is_err());
    assert!(core.start_engine().is_err());
    assert!(TcpListener::bind(addr).is_ok());
    fs::remove_dir(&ledger).unwrap();
    assert!(UnifiedCore::boot(dir.path().to_owned()).is_err());
    core.shutdown().unwrap();
    assert!(core.diagnostic().is_none());
    assert_eq!(
        core.lifecycle
            .persistence
            .load_ledger()
            .unwrap()
            .unclassified_up_bytes,
        4
    );
}

#[test]
fn desktop_boot_leaves_listener_stopped_by_default_and_skips_ledger_persistence() {
    let addr = free_addr();
    let dir = profile(addr);
    let ledger = dir.path().join("usage_ledger.json");
    fs::write(&ledger, br#"{"per_app_up_bytes":{"prior":99}}"#).unwrap();

    let core = UnifiedCore::boot_desktop(dir.path().to_owned()).unwrap();
    assert_eq!(core.engine_status(), EngineStatus::Stopped);
    assert!(core.diagnostic().is_none());
    // Startup leaves an in-memory log entry confirming listener stays stopped.
    let startup_logs = core.telemetry.mem_logs().snapshot("startup", None, 10);
    assert!(!startup_logs.entries.is_empty());
    // Desktop sessions start clean at zero instead of carrying over previous runs.
    assert_eq!(core.telemetry.snapshot(10).total_up_bytes, 0);
    core.telemetry.add_live_bytes(11, 22);

    // Updating rules/config while stopped keeps the listener off until explicit Start.
    let mut cfg = core.config.read().clone();
    cfg.mixed_listen_addr = free_addr().to_string();
    core.apply_config(cfg).unwrap();
    assert_eq!(core.engine_status(), EngineStatus::Stopped);

    core.shutdown().unwrap();
    // Session-only desktop shutdown leaves disk usage_ledger.json untouched.
    assert_eq!(
        fs::read_to_string(&ledger).unwrap(),
        r#"{"per_app_up_bytes":{"prior":99}}"#
    );
}
