//! Synchronize at the actual save boundary or fill the blocking pool. No sleep-based races.

use super::*;
use std::sync::atomic::AtomicUsize;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::thread;
use std::time::Duration;

const DEADLINE: Duration = Duration::from_secs(8);

fn change(core: &UnifiedCore) -> AppCommand {
    let mut cfg = core.config.read().clone();
    cfg.default_action = RuleAction::Direct;
    AppCommand::Apply(Box::new(cfg))
}

struct SaveBarrier {
    entered: Receiver<()>,
    resume: Sender<()>,
    saves: Arc<AtomicUsize>,
}

fn pause_first_save(core: &UnifiedCore) -> SaveBarrier {
    let (enter, entered) = channel();
    let (resume, resume_rx) = channel();
    let saves = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&saves);
    *core.lifecycle.before_save.lock() = Some(Box::new(move || {
        if count.fetch_add(1, Ordering::Relaxed) == 0 {
            enter.send(()).unwrap();
            resume_rx.recv_timeout(DEADLINE).unwrap();
        }
    }));
    SaveBarrier {
        entered,
        resume,
        saves,
    }
}

fn start_shutdown(core: &Arc<UnifiedCore>) -> Receiver<Result<()>> {
    let (complete, finished) = channel();
    let owner = Arc::clone(core);
    thread::spawn(move || complete.send(owner.shutdown()).unwrap());
    core.commands
        .wait_for_state(CommandState::Closing, DEADLINE);
    assert_eq!(core.command_state(), CommandState::Closing);
    assert!(core
        .try_submit(AppCommand::Stop, core.config_revision())
        .is_err());
    assert!(finished.try_recv().is_err());
    finished
}

#[test]
fn submission_and_progress_do_not_wait_for_session_config_or_engine_locks() {
    let (_dir, core, _) = fixture();
    let revision = core.config_revision();
    let pending = thread::scope(|scope| {
        let _session = core.lifecycle.session.lock();
        let _profile = core.config.0.write();
        let _engine = core.lifecycle.active_engine.write();
        let (tx, rx) = channel();
        let app = &core;
        scope.spawn(move || {
            let task = app.try_submit(AppCommand::Stop, revision).unwrap();
            assert_eq!(app.command_state(), CommandState::Stopping);
            assert_eq!(app.config_revision(), revision);
            assert!(app.try_submit(AppCommand::Start, revision).is_err());
            assert!(app.probe_node("unknown").is_err());
            tx.send(task).unwrap();
        });
        rx.recv_timeout(DEADLINE)
            .expect("submission waited on a lifecycle lock")
    });
    assert_eq!(core.runtime().block_on(pending).unwrap(), revision);
    assert_eq!(core.engine_status(), EngineStatus::Stopped);
    assert_eq!(core.command_state(), CommandState::Idle);
}

#[test]
fn duplicate_and_stale_submissions_never_reach_a_second_save() {
    let (dir, core, _) = fixture();
    let old = fs::read(dir.path().join("config.toml")).unwrap();
    let revision = core.config_revision();
    let barrier = pause_first_save(&core);
    let pending = core.try_submit(change(&core), revision).unwrap();
    // The operation must start even though the completion has never been polled.
    barrier.entered.recv_timeout(DEADLINE).unwrap();
    assert_eq!(core.command_state(), CommandState::Applying);
    assert!(core.try_submit(change(&core), revision).is_err());
    assert!(core.stop_engine().is_err());
    assert_eq!(core.config_revision(), revision);
    assert_eq!(fs::read(dir.path().join("config.toml")).unwrap(), old);
    barrier.resume.send(()).unwrap();
    assert_eq!(core.runtime().block_on(pending).unwrap(), revision + 1);
    let stale = core.try_submit(change(&core), revision).unwrap();
    let error = core.runtime().block_on(stale).unwrap_err();
    assert!(error.to_string().contains("配置已变更"));
    assert_eq!(barrier.saves.load(Ordering::Relaxed), 1);
    assert_eq!(fs::read(dir.path().join("config.toml.bak")).unwrap(), old);
    assert_eq!(core.config.read().default_action, RuleAction::Direct);
}

#[test]
fn shutdown_drains_running_save_even_when_callback_is_dropped() {
    let (dir, core, local) = fixture();
    let barrier = pause_first_save(&core);
    drop(core.try_submit(change(&core), 1).unwrap());
    barrier.entered.recv_timeout(DEADLINE).unwrap();
    let finished = start_shutdown(&core);
    assert!(UnifiedCore::boot(dir.path().to_owned()).is_err());
    assert!(TcpListener::bind(local).is_err());
    core.telemetry.add_live_bytes(3, 7);
    barrier.resume.send(()).unwrap();
    finished.recv_timeout(DEADLINE).unwrap().unwrap();
    assert_eq!(core.config_revision(), 2);
    assert_eq!(core.command_state(), CommandState::Closing);
    assert_eq!(barrier.saves.load(Ordering::Relaxed), 1);
    assert!(TcpListener::bind(local).is_ok());
    let reopened = UnifiedCore::boot(dir.path().to_owned()).unwrap();
    assert_eq!(reopened.config.read().default_action, RuleAction::Direct);
    assert_eq!(reopened.telemetry.snapshot(0).total_up_bytes, 3);
    assert_eq!(reopened.telemetry.snapshot(0).total_down_bytes, 7);
}

#[test]
fn shutdown_drains_an_accepted_command_still_queued_in_tokio() {
    verify_queued_shutdown(false);
}

#[test]
fn failed_queued_write_releases_permit_and_keeps_the_old_profile() {
    verify_queued_shutdown(true);
}

fn verify_queued_shutdown(fail_write: bool) {
    let (dir, core, local) = fixture();
    if fail_write {
        fs::create_dir(dir.path().join("config.toml.bak")).unwrap();
    }
    let (ready, entered) = channel();
    let mut workers = Vec::new();
    for _ in 0..MAX_BLOCKING_THREADS {
        let ready = ready.clone();
        let (resume, wait) = channel::<()>();
        let worker = core.runtime().spawn_blocking(move || {
            ready.send(()).unwrap();
            wait.recv_timeout(DEADLINE).unwrap();
        });
        workers.push((resume, worker));
    }
    for _ in &workers {
        entered.recv_timeout(DEADLINE).unwrap();
    }
    let barrier = pause_first_save(&core);
    let cmd = change(&core);
    let started = std::time::Instant::now();
    let pending = core.try_submit(cmd, 1).unwrap();
    let admission = started.elapsed();
    assert_eq!(core.command_state(), CommandState::Applying);
    assert!(core.try_submit(change(&core), 1).is_err());
    let closing = std::time::Instant::now();
    let finished = start_shutdown(&core);
    assert_eq!(barrier.saves.load(Ordering::Relaxed), 0);
    assert!(TcpListener::bind(local).is_err());
    assert!(UnifiedCore::boot(dir.path().to_owned()).is_err());
    for (resume, task) in workers {
        resume.send(()).unwrap();
        core.runtime().block_on(task).unwrap();
    }
    barrier.entered.recv_timeout(DEADLINE).unwrap();
    let until_save = started.elapsed();
    assert!(finished.try_recv().is_err());
    barrier.resume.send(()).unwrap();
    finished.recv_timeout(DEADLINE).unwrap().unwrap();
    let drain = closing.elapsed();
    let result = core.runtime().block_on(pending);
    let expected = if fail_write {
        assert!(result.unwrap_err().to_string().contains("配置保存失败"));
        assert_eq!(core.config_revision(), 1);
        RuleAction::Block
    } else {
        assert_eq!(result.unwrap(), 2);
        RuleAction::Direct
    };
    assert_eq!(barrier.saves.load(Ordering::Relaxed), 1);
    assert_eq!(core.command_state(), CommandState::Closing);
    assert_eq!(core.config.read().default_action, expected);
    assert!(TcpListener::bind(local).is_ok());
    core.shutdown().unwrap();
    let reopened = UnifiedCore::boot(dir.path().to_owned()).unwrap();
    assert_eq!(reopened.config.read().default_action, expected);
    eprintln!("受控排队，模拟保存失败={fail_write}，受理={admission:?}，到写入点={until_save:?}，关闭含测试同步={drain:?}");
}

#[test]
fn last_owner_waits_for_accepted_work_without_a_controller_cycle() {
    let (dir, core, local) = fixture();
    let barrier = pause_first_save(&core);
    let closed = Arc::clone(&core.commands);
    let weak = Arc::downgrade(&core);
    drop(core.try_submit(change(&core), 1).unwrap());
    barrier.entered.recv_timeout(DEADLINE).unwrap();
    let owner = thread::spawn(move || drop(core));
    closed.wait_for_state(CommandState::Closing, DEADLINE);
    assert!(weak.upgrade().is_none());
    assert!(TcpListener::bind(local).is_err());
    barrier.resume.send(()).unwrap();
    owner.join().unwrap();
    let reopened = UnifiedCore::boot(dir.path().to_owned()).unwrap();
    assert_eq!(reopened.config.read().default_action, RuleAction::Direct);
}
