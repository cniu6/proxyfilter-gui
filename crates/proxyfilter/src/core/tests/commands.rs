use super::*;
use std::time::Duration;

const DEADLINE: Duration = Duration::from_secs(8);

fn submit(core: &UnifiedCore, cmd: AppCommand, expected: u64) -> Result<u64> {
    let completion = core.try_submit(cmd, expected)?;
    core.runtime().block_on(async {
        tokio::time::timeout(DEADLINE, completion)
            .await
            .expect("transaction did not finish")
    })
}

#[test]
fn async_commands_report_only_published_revisions_and_actual_listener_state() {
    let (dir, core, local) = fixture();
    let (revision, mut cfg) = core.config_snapshot();
    assert_eq!(core.command_state(), CommandState::Idle);
    assert_eq!(submit(&core, AppCommand::Stop, revision).unwrap(), revision);
    assert!(TcpListener::bind(local).is_ok());
    cfg.default_action = RuleAction::Direct;
    assert_eq!(
        submit(&core, AppCommand::Apply(Box::new(cfg)), revision).unwrap(),
        revision + 1
    );
    assert_eq!(core.engine_status(), EngineStatus::Stopped);
    let mode = EngineMode::SystemProxyPac;
    assert_eq!(
        submit(&core, AppCommand::Switch(mode), revision + 1).unwrap(),
        revision + 2
    );
    assert_eq!(
        submit(&core, AppCommand::Start, revision + 2).unwrap(),
        revision + 2
    );
    assert_eq!(core.command_state(), CommandState::Idle);
    assert!(TcpListener::bind(local).is_err());
    let persisted = PersistenceStore::new(dir.path()).load_or_default().unwrap();
    assert_eq!(persisted.default_action, RuleAction::Direct);
    assert_eq!(persisted.active_engine, mode);
    assert!(persisted.manual_pac_enabled);
}

#[test]
fn stale_commands_cannot_mutate_the_profile_or_listener() {
    let (dir, core, local) = fixture();
    let (stale, old) = core.config_snapshot();
    let mut current = old.clone();
    current.default_action = RuleAction::Direct;
    core.apply_config(current).unwrap();
    let file = dir.path().join("config.toml");
    let primary = fs::read(&file).unwrap();
    let backup = file.with_extension("toml.bak");
    let previous = fs::read(&backup).unwrap();
    let rules = core.rule_engine.version();
    for cmd in [
        AppCommand::Apply(Box::new(old)),
        AppCommand::Switch(EngineMode::SystemProxyPac),
        AppCommand::Stop,
    ] {
        let error = submit(&core, cmd, stale).unwrap_err();
        assert!(error.to_string().contains("配置已变更"));
        assert_eq!(core.config_revision(), stale + 1);
        assert_eq!(core.rule_engine.version(), rules);
        assert_eq!(core.command_state(), CommandState::Idle);
        assert_eq!(core.engine_status(), EngineStatus::Running);
        assert!(TcpListener::bind(local).is_err());
        assert_eq!(fs::read(&file).unwrap(), primary);
        assert_eq!(fs::read(&backup).unwrap(), previous);
    }
    core.stop_engine().unwrap();
    assert!(submit(&core, AppCommand::Start, stale).is_err());
    assert!(TcpListener::bind(local).is_ok());
}

#[test]
fn async_failures_keep_errors_old_config_and_reservations_consistent() {
    let (dir, core, local) = fixture();
    let (revision, mut cfg) = core.config_snapshot();
    let file = dir.path().join("config.toml");
    let original = fs::read(&file).unwrap();
    let rules = core.rule_engine.version();
    let busy = reserve();
    let free = free_addr();
    fs::create_dir(file.with_extension("toml.bak")).unwrap();
    let pac = submit(
        &core,
        AppCommand::Switch(EngineMode::SystemProxyPac),
        revision,
    )
    .unwrap_err();
    assert!(pac.to_string().contains("配置保存失败"));
    assert!(!core.config.read().manual_pac_enabled);
    assert_eq!(core.config_revision(), revision);
    assert_eq!(
        core.lifecycle.active_engine.read().mode(),
        EngineMode::MixedInbound
    );
    for (target, reason) in [
        ("0.0.0.0:0".to_owned(), "仅允许回环地址"),
        (busy.local_addr().unwrap().to_string(), "端口已被占用"),
        (free.to_string(), "配置保存失败"),
    ] {
        cfg.mixed_listen_addr = target;
        let error = submit(&core, AppCommand::Apply(Box::new(cfg.clone())), revision).unwrap_err();
        assert!(error.to_string().contains(reason), "{error:#}");
        assert_eq!(core.config_revision(), revision);
        assert_eq!(core.rule_engine.version(), rules);
        assert_eq!(core.command_state(), CommandState::Idle);
        assert_eq!(core.config.read().mixed_listen_addr, local.to_string());
        assert!(TcpListener::bind(local).is_err());
        assert!(TcpListener::bind(free).is_ok());
        assert_eq!(fs::read(&file).unwrap(), original);
    }
}
