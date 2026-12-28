mod bundle;
mod command_races;
mod commands;
mod encryption;
mod health;
mod latency;
mod ports;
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

/// A loopback address for the code under test to bind. The ports behind `:0`
/// come from the range the system also hands to outgoing connections and to
/// other tests, which may claim one the moment it is released. Ports below
/// that range are only taken by someone asking for that very number.
fn free_addr() -> SocketAddr {
    use std::hash::{BuildHasher, RandomState};
    use std::sync::atomic::{AtomicU16, Ordering};
    const FIRST: u16 = 20_000;
    const COUNT: u16 = 12_000;
    static START: std::sync::LazyLock<u16> =
        std::sync::LazyLock::new(|| (RandomState::new().hash_one(()) % u64::from(COUNT)) as u16);
    static NEXT: AtomicU16 = AtomicU16::new(0);
    for _ in 0..COUNT {
        let step = NEXT.fetch_add(1, Ordering::Relaxed) % COUNT;
        let port = FIRST + (*START + step) % COUNT;
        if let Ok(probe) = TcpListener::bind(("127.0.0.1", port)) {
            return probe.local_addr().unwrap();
        }
    }
    panic!("no free loopback port in {FIRST}..{}", FIRST + COUNT);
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
    // An inert stub on non-macOS / non-Linux platforms; switching to an unavailable
    // platform redirect engine must be rejected without modifying the active listener.
    let unavailable = if cfg!(target_os = "macos") {
        EngineMode::NftRedirect
    } else {
        EngineMode::PfRedirect
    };
    assert!(core.switch_engine(unavailable).is_err());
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
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    fs::write(&path, b"{broken").unwrap();
    assert!(UnifiedCore::boot(dir.path().to_owned()).is_err());
    assert_eq!(fs::read(&path).unwrap(), b"{broken");
}

#[test]
fn dropping_last_owner_unlocks_storage_and_stops_engine() {
    let (dir, core, addr) = fixture();
    assert!(UnifiedCore::boot(dir.path().to_owned()).is_err());
    let weak = Arc::downgrade(&core);
    drop(core);
    assert!(weak.upgrade().is_none());
    assert!(TcpListener::bind(addr).is_ok());
    let next = UnifiedCore::boot(dir.path().to_owned()).unwrap();
    next.shutdown().unwrap();
}

#[test]
fn desktop_boot_starts_listener_by_default_and_respects_disabled_flag() {
    let addr = free_addr();
    let dir = profile(addr);

    let core = UnifiedCore::boot_desktop(dir.path().to_owned()).unwrap();
    assert_eq!(core.engine_status(), EngineStatus::Running);
    assert!(core.diagnostic().is_none());
    core.shutdown().unwrap();

    // Explicit auto_start_listener = false keeps the listener off until Start.
    let addr2 = free_addr();
    let dir2 = profile(addr2);
    let store = PersistenceStore::new(dir2.path());
    let off = AppConfig {
        active_engine: EngineMode::MixedInbound,
        auto_start_listener: false,
        mixed_listen_addr: addr2.to_string(),
        ..Default::default()
    };
    store.save_config(&off).unwrap();

    let core2 = UnifiedCore::boot_desktop(dir2.path().to_owned()).unwrap();
    assert_eq!(core2.engine_status(), EngineStatus::Stopped);
    assert!(core2.diagnostic().is_none());
    let startup_logs = core2.telemetry.mem_logs().snapshot("startup", None, 10);
    assert!(!startup_logs.entries.is_empty());
    assert_eq!(core2.telemetry.snapshot(10).total_up_bytes, 0);

    let mut cfg = core2.config.read().clone();
    cfg.mixed_listen_addr = free_addr().to_string();
    core2.apply_config(cfg).unwrap();
    assert_eq!(core2.engine_status(), EngineStatus::Stopped);

    core2.shutdown().unwrap();
}

#[test]
fn desktop_auto_start_defers_only_when_host_needs_elevation_without_strict_mode() {
    use proxyfilter_engine::ReadinessLevel::*;
    assert!(super::should_defer_for_elevation(
        true,
        true,
        false,
        NeedsElevation
    ));
    assert!(!super::should_defer_for_elevation(
        true,
        true,
        true,
        NeedsElevation
    ));
    assert!(!super::should_defer_for_elevation(
        false,
        true,
        false,
        NeedsElevation
    ));
    assert!(!super::should_defer_for_elevation(
        true,
        false,
        false,
        NeedsElevation
    ));
    assert!(!super::should_defer_for_elevation(true, true, false, Ready));
}

#[test]
fn a_cleanup_notice_can_be_dismissed_and_errors_stay() {
    let (_dir, core, _addr) = fixture();
    core.recovery.lock().push(super::notices::LEFTOVERS_CLEARED);
    assert!(core.has_recovery_notice());
    assert!(core.diagnostic().unwrap().contains("PF1007"));
    core.dismiss_recovery_notice();
    assert!(!core.has_recovery_notice());
    assert!(core.diagnostic().is_none());
    core.shutdown().unwrap();
}

#[cfg(feature = "console")]
#[test]
fn a_failed_port_check_reaches_the_live_log() {
    let closed = free_addr();
    let dir = profile(free_addr());
    let core = UnifiedCore::boot(dir.path().to_owned()).unwrap();
    let check = core.check_port("127.0.0.1".into(), closed.port()).unwrap();
    let problem = core.runtime().block_on(check).unwrap().unwrap_err();
    let logs = core.telemetry.mem_logs().snapshot(problem.code(), None, 5);
    assert_eq!(logs.entries[0].level, proxyfilter_core::MemLogLevel::Warn);
    core.shutdown().unwrap();
}

#[test]
fn failed_reserve_or_save_restores_strict_permit_for_running_listener() {
    let (dir, core, addr) = fixture();
    core.enable_strict_for_test();
    assert!(core.strict_status().on && core.strict_status().routing);

    // 1. Candidate port reservation fails (PF1016): running listener must keep its strict permit open.
    let occupied = reserve();
    let mut bad_port = core.config.read().clone();
    bad_port.mixed_listen_addr = occupied.local_addr().unwrap().to_string();
    assert!(core.apply_config(bad_port).is_err());
    assert_eq!(core.engine_status(), EngineStatus::Running);
    assert!(
        core.strict_status().routing,
        "strict permit stayed closed after failed candidate port reservation"
    );

    // 2. Disk write fails (PF1017): running listener must keep its strict permit open.
    let bak = dir.path().join("config.toml.bak");
    let _ = fs::remove_file(&bak);
    fs::create_dir(&bak).unwrap();
    let mut save_fail = core.config.read().clone();
    save_fail.mixed_listen_addr = free_addr().to_string();
    assert!(core.apply_config(save_fail).is_err());
    fs::remove_dir(&bak).unwrap();
    assert_eq!(core.config.read().mixed_listen_addr, addr.to_string());
    assert_eq!(core.engine_status(), EngineStatus::Running);
    assert!(
        core.strict_status().routing,
        "strict permit stayed closed after failed disk write"
    );

    core.shutdown().unwrap();
}
