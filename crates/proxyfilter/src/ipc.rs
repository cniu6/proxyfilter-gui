//! Cross-session control channel: the server side of a background instance
//! (`--headless` / `--service`) and the client side used by `--ipc-status` and
//! the desktop window's remote control mode.
//!
//! The transport lives in `proxyfilter_engine::ipc`, the wire format in
//! `proxyfilter_core::ipc`. Nothing here executes client-supplied commands or
//! paths: every request maps to one fixed `UnifiedCore` operation.

use crate::core::UnifiedCore;
use crate::i18n::ipc as tr;
use crate::problem::Problem;
use anyhow::Result;
use proxyfilter_core::ipc::{
    codes, ConnectionsReport, EngineBrief, ErrorKind, ListenerState, ProfileBrief, ProtocolError,
    Reply, Request, Response, ResponseBody, RuleHitsReport, RunMode, StatusReport,
    MAX_CONNECTION_RECORDS, MAX_LOG_ENTRIES, PROTOCOL_VERSION,
};
use proxyfilter_engine::ipc::{call, ClientError, Endpoint, Handler, IpcServer};
use proxyfilter_engine::EngineStatus;
use std::path::Path;
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

const UNREACHABLE: Problem = Problem::new(tr::unreachable, codes::UNREACHABLE);
const TIMEOUT: Problem = Problem::new(tr::timeout, codes::TIMEOUT);
const PROTOCOL: Problem = Problem::new(tr::protocol, codes::PROTOCOL);
const VERSION: Problem = Problem::new(tr::version, codes::VERSION);
const PEER_REJECTED: Problem = Problem::new(tr::peer_rejected, codes::PEER_REJECTED);
const FAILED: Problem = Problem::new(tr::failed, codes::COMMAND_FAILED);
const BUSY: Problem = Problem::new(tr::busy, codes::SERVER_BUSY);

/// Time budget for a status query, and for control commands that may restart
/// a listener.
pub(crate) const QUERY_TIMEOUT: Duration = Duration::from_secs(3);
#[cfg_attr(not(feature = "desktop"), allow(dead_code))]
pub(crate) const CONTROL_TIMEOUT: Duration = Duration::from_secs(60);

/// Delay before a requested shutdown begins, so the acknowledgement can be
/// written first.
const SHUTDOWN_GRACE: Duration = Duration::from_millis(300);

/// Process exit status for a diagnostic code of this family: 3 nothing
/// listening, 4 timeout, 5 untrusted peer, 6 protocol or version problem,
/// 7 any other IPC code, otherwise 1.
pub(crate) fn exit_status(code: &str) -> u8 {
    match code {
        codes::UNREACHABLE => 3,
        codes::TIMEOUT => 4,
        codes::PEER_REJECTED => 5,
        codes::PROTOCOL | codes::VERSION | codes::OVERSIZE => 6,
        other if other.starts_with("PF52") => 7,
        _ => 1,
    }
}

/// Starts serving this instance. A failure never stops the instance: remote
/// control is simply unavailable and the PF code goes to the journal.
pub(crate) fn serve(
    core: &Arc<UnifiedCore>,
    mode: RunMode,
    shutdown: Arc<dyn Fn() + Send + Sync>,
) -> Option<IpcServer> {
    match try_serve(core, mode, shutdown) {
        Ok(server) => Some(server),
        Err(_) => {
            core.journal().record(codes::BIND_FAILED);
            None
        }
    }
}

fn try_serve(
    core: &Arc<UnifiedCore>,
    mode: RunMode,
    shutdown: Arc<dyn Fn() + Send + Sync>,
) -> std::io::Result<IpcServer> {
    let endpoint = Endpoint::for_data_dir(&core.data_dir)?;
    let started = Instant::now();
    let weak: Weak<UnifiedCore> = Arc::downgrade(core);
    let handler: Handler = Arc::new(move |request| match weak.upgrade() {
        Some(core) => handle(&core, started, mode, &shutdown, request),
        None => Response::error(codes::COMMAND_FAILED, ErrorKind::Failed),
    });
    IpcServer::start(endpoint, handler)
}

/// Handler used by headless runs: a remote shutdown wakes `wait_for_exit`.
pub(crate) fn serve_headless(core: &Arc<UnifiedCore>) -> Option<IpcServer> {
    let weak = Arc::downgrade(core);
    serve(
        core,
        RunMode::Headless,
        Arc::new(move || {
            if let Some(core) = weak.upgrade() {
                core.request_exit();
            }
        }),
    )
}

fn done(result: Result<()>) -> Response {
    match result {
        Ok(()) => Response::ok(Reply::Ack),
        Err(error) => {
            let problem = Problem::from_error(&error);
            let kind = if problem.code() == BUSY_CORE_CODE {
                ErrorKind::Busy
            } else {
                ErrorKind::Failed
            };
            Response::error(problem.code(), kind)
        }
    }
}

/// `PF1013`: another lifecycle command is running.
const BUSY_CORE_CODE: &str = "PF1013";

fn listener_state(status: EngineStatus) -> ListenerState {
    match status {
        EngineStatus::Stopped => ListenerState::Stopped,
        EngineStatus::Running => ListenerState::Running,
        EngineStatus::StubReady => ListenerState::StubReady,
        EngineStatus::Degraded => ListenerState::Degraded,
    }
}

fn status_report(core: &UnifiedCore, started: Instant, mode: RunMode) -> StatusReport {
    let telemetry = core.telemetry.snapshot(0);
    StatusReport {
        app_version: crate::VERSION.to_owned(),
        protocol: PROTOCOL_VERSION,
        run_mode: mode,
        engine: core.config.read().active_engine,
        listener: listener_state(core.engine_status()),
        uptime_secs: started.elapsed().as_secs(),
        config_revision: core.config_revision(),
        active_profile: core.active_profile(),
        last_error: core.last_error_code().map(str::to_owned),
        active_connections: telemetry.active_connections as u64,
        total_connections: telemetry.total_connections,
        blocked_connections: telemetry.blocked_connections,
        error_connections: telemetry.error_connections,
        total_up_bytes: telemetry.total_up_bytes,
        total_down_bytes: telemetry.total_down_bytes,
        daemon_rss_kb: telemetry.daemon_rss_kb,
        busy: core.command_state() != crate::core::CommandState::Idle,
        engines: core
            .engine_descriptors()
            .into_iter()
            .map(|d| EngineBrief {
                mode: d.mode,
                name: d.name.to_owned(),
                runnable: d.stage.runnable(),
            })
            .collect(),
    }
}

/// Maps one request onto one fixed operation of the core.
pub(crate) fn handle(
    core: &UnifiedCore,
    started: Instant,
    mode: RunMode,
    shutdown: &Arc<dyn Fn() + Send + Sync>,
    request: Request,
) -> Response {
    match request {
        Request::Ping => Response::ok(Reply::Pong {
            protocol: PROTOCOL_VERSION,
        }),
        Request::Version => Response::ok(Reply::Version {
            app_version: crate::VERSION.to_owned(),
            protocol: PROTOCOL_VERSION,
        }),
        Request::Status => {
            Response::ok(Reply::Status(Box::new(status_report(core, started, mode))))
        }
        Request::StartListener => done(core.start_engine()),
        Request::StopListener => done(core.stop_engine()),
        Request::RestartListener => done(core.stop_engine().and_then(|()| core.start_engine())),
        Request::ReloadConfig => done(core.reload_config()),
        Request::SwitchEngine { engine } => done(core.switch_engine(engine)),
        Request::SwitchProfile { id } => done(core.switch_profile(&id).map(|_| ())),
        Request::ListProfiles => match core.list_profiles() {
            Ok(list) => Response::ok(Reply::Profiles {
                active: core.active_profile(),
                profiles: list
                    .into_iter()
                    .filter(|info| info.error.is_none())
                    .map(|info| ProfileBrief {
                        id: info.id,
                        name: info.name,
                    })
                    .collect(),
            }),
            Err(error) => done(Err(error)),
        },
        Request::LogTail { limit } => {
            let snapshot =
                core.telemetry
                    .mem_logs()
                    .snapshot("", None, limit.clamp(1, MAX_LOG_ENTRIES));
            Response::ok(Reply::Logs {
                entries: snapshot.entries,
                total_recorded: snapshot.total_recorded,
            })
        }
        Request::Connections { limit } => {
            let snapshot = core
                .telemetry
                .snapshot(limit.clamp(1, MAX_CONNECTION_RECORDS));
            Response::ok(Reply::Connections(ConnectionsReport {
                active: snapshot.active_connections as u64,
                total: snapshot.total_connections,
                records: snapshot.recent_connections,
            }))
        }
        Request::RuleHits => Response::ok(Reply::RuleHits(RuleHitsReport {
            hits: core.rule_engine.hit_snapshot().into_iter().collect(),
            default_hits: core.rule_engine.default_hit_count(),
        })),
        Request::Shutdown => {
            let shutdown = Arc::clone(shutdown);
            std::thread::spawn(move || {
                std::thread::sleep(SHUTDOWN_GRACE);
                shutdown();
            });
            Response::ok(Reply::Ack)
        }
    }
}

/// Why a request to a background instance did not produce a reply.
#[derive(Debug)]
pub(crate) enum Failure {
    Transport(ClientError),
    /// The instance answered with an error; `code` is its PF code.
    Remote {
        #[cfg_attr(not(feature = "desktop"), allow(dead_code))]
        code: String,
        kind: ErrorKind,
    },
}

impl Failure {
    /// The code to show or log. Remote failures keep the instance's own code.
    #[cfg_attr(not(feature = "desktop"), allow(dead_code))]
    pub(crate) fn code(&self) -> String {
        match self {
            Self::Transport(error) => error.code().to_owned(),
            Self::Remote { code, .. } => code.clone(),
        }
    }

    pub(crate) fn problem(&self) -> Problem {
        match self {
            Self::Transport(ClientError::Unreachable) => UNREACHABLE,
            Self::Transport(ClientError::Rejected) => PEER_REJECTED,
            Self::Transport(ClientError::Protocol(ProtocolError::Timeout)) => TIMEOUT,
            Self::Transport(ClientError::Protocol(ProtocolError::VersionMismatch { .. })) => {
                VERSION
            }
            Self::Transport(ClientError::Protocol(_)) => PROTOCOL,
            Self::Remote { kind, .. } => match kind {
                ErrorKind::Busy => BUSY,
                ErrorKind::Unsupported => VERSION,
                ErrorKind::BadRequest | ErrorKind::Failed => FAILED,
            },
        }
    }
}

pub(crate) fn send(
    data_dir: &Path,
    request: &Request,
    timeout: Duration,
) -> Result<Reply, Failure> {
    let endpoint = Endpoint::for_data_dir(data_dir).map_err(|err| {
        #[cfg(target_os = "macos")]
        {
            use std::io::Write;
            let _ = writeln!(
                std::io::stderr(),
                "IPC_MAC_ENDPOINT_ERR dir={} err={err:?}",
                data_dir.display()
            );
        }
        Failure::Transport(ClientError::Unreachable)
    })?;
    match call(&endpoint, request, timeout)
        .map_err(Failure::Transport)?
        .body
    {
        ResponseBody::Ok { data } => Ok(data),
        ResponseBody::Error { code, kind } => Err(Failure::Remote { code, kind }),
    }
}

pub(crate) fn status(data_dir: &Path, timeout: Duration) -> Result<StatusReport, Failure> {
    match send(data_dir, &Request::Status, timeout)? {
        Reply::Status(report) => Ok(*report),
        _ => Err(Failure::Transport(ClientError::Protocol(
            ProtocolError::BadJson,
        ))),
    }
}

/// One line of JSON; carries no configuration, credentials or addresses.
pub(crate) fn status_line(report: &StatusReport) -> String {
    serde_json::json!({ "ok": true, "status": report }).to_string()
}

/// `--ipc-status`: prints one JSON line, or fails with a PF code.
pub(crate) fn print_status(data_dir: &Path) -> Result<()> {
    let report = status(data_dir, QUERY_TIMEOUT).map_err(|f| anyhow::Error::new(f.problem()))?;
    println!("{}", status_line(&report));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::CommandState;
    use proxyfilter_core::{AppConfig, EngineMode, PersistenceStore, RuleAction};
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicBool, Ordering};

    fn free_addr() -> std::net::SocketAddr {
        TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
    }

    /// An isolated profile whose control channel lives in its own temp dir.
    fn instance() -> (tempfile::TempDir, Arc<UnifiedCore>, Arc<AtomicBool>) {
        for _ in 0..16 {
            let dir = tempfile::Builder::new()
                .prefix("pfipc")
                .tempdir_in(if cfg!(unix) {
                    std::path::PathBuf::from("/tmp")
                } else {
                    std::env::temp_dir()
                })
                .unwrap();
            let cfg = AppConfig {
                active_engine: EngineMode::MixedInbound,
                mixed_listen_addr: free_addr().to_string(),
                default_action: RuleAction::Block,
                ..Default::default()
            };
            PersistenceStore::new(dir.path()).save_config(&cfg).unwrap();
            let core = UnifiedCore::boot(dir.path().to_owned()).unwrap();
            if core.engine_status() == EngineStatus::Running {
                return (dir, core, Arc::new(AtomicBool::new(false)));
            }
        }
        panic!("listener did not start");
    }

    fn started(core: &Arc<UnifiedCore>, flag: &Arc<AtomicBool>) -> IpcServer {
        let flag = Arc::clone(flag);
        match try_serve(
            core,
            RunMode::Headless,
            Arc::new(move || flag.store(true, Ordering::Release)),
        ) {
            Ok(server) => server,
            Err(err) => {
                use std::io::Write;
                let dir_meta = std::fs::symlink_metadata(&core.data_dir).ok();
                let _ = writeln!(
                    std::io::stderr(),
                    "IPC_DIAG bind failed dir={} meta={dir_meta:?} err={err:?}",
                    core.data_dir.display()
                );
                panic!("control channel bind failed: {err:?}");
            }
        }
    }

    fn ask(dir: &Path, request: Request) -> Result<Reply, Failure> {
        let res = send(dir, &request, Duration::from_secs(20));
        if let Err(ref err) = res {
            if err.code().starts_with("PF52") {
                use std::io::Write;
                let _ = writeln!(std::io::stderr(), "IPC_DIAG ask err={:?}", err.code());
            }
        }
        res
    }

    #[test]
    fn status_reports_live_state_without_secrets() {
        let (dir, core, flag) = instance();
        let _server = started(&core, &flag);
        let report = match status(dir.path(), QUERY_TIMEOUT) {
            Ok(r) => r,
            Err(err) => {
                use std::io::Write;
                let _ = writeln!(std::io::stderr(), "IPC_DIAG status err={}", err.code());
                panic!("status failed: {}", err.code());
            }
        };
        assert_eq!(report.listener, ListenerState::Running);
        assert_eq!(report.engine, EngineMode::MixedInbound);
        assert_eq!(report.protocol, PROTOCOL_VERSION);
        assert_eq!(report.run_mode, RunMode::Headless);
        assert!(report.engines.iter().any(|e| e.runnable));
        let line = status_line(&report);
        assert!(!line.contains('\n'));
        let json: serde_json::Value = serde_json::from_str(&line).unwrap();
        assert_eq!(json["ok"], true);
        // Nothing from the profile leaks into the status.
        let addr = core.config.read().mixed_listen_addr.clone();
        assert!(!line.contains(&addr));
        assert!(!line.contains(dir.path().to_string_lossy().as_ref()));
    }

    #[test]
    fn listener_can_be_stopped_started_and_restarted_remotely() {
        let (dir, core, flag) = instance();
        let _server = started(&core, &flag);
        assert!(matches!(
            ask(dir.path(), Request::StopListener),
            Ok(Reply::Ack)
        ));
        assert_eq!(core.engine_status(), EngineStatus::Stopped);
        assert_eq!(
            status(dir.path(), QUERY_TIMEOUT).unwrap().listener,
            ListenerState::Stopped
        );
        assert!(matches!(
            ask(dir.path(), Request::StartListener),
            Ok(Reply::Ack)
        ));
        assert_eq!(core.engine_status(), EngineStatus::Running);
        assert!(matches!(
            ask(dir.path(), Request::RestartListener),
            Ok(Reply::Ack)
        ));
        assert_eq!(core.engine_status(), EngineStatus::Running);
        assert_eq!(core.command_state(), CommandState::Idle);
    }

    #[test]
    fn rejected_commands_report_a_pf_code_and_change_nothing() {
        let (dir, core, flag) = instance();
        let _server = started(&core, &flag);
        let revision = core.config_revision();
        let unavailable = if cfg!(target_os = "macos") {
            EngineMode::NftRedirect
        } else {
            EngineMode::PfRedirect
        };
        let Err(Failure::Remote { code, .. }) = ask(
            dir.path(),
            Request::SwitchEngine {
                engine: unavailable,
            },
        ) else {
            panic!("unavailable engine must be refused");
        };
        assert!(code.starts_with("PF"));
        // Hostile profile ids are rejected by the library, not traversed.
        for id in ["../../etc/passwd", "..\\..\\x", "", "a/b", "nul"] {
            assert!(
                matches!(
                    ask(dir.path(), Request::SwitchProfile { id: id.into() }),
                    Err(Failure::Remote { .. })
                ),
                "{id:?}"
            );
        }
        assert_eq!(core.config_revision(), revision);
        assert_eq!(core.engine_status(), EngineStatus::Running);
    }

    #[test]
    fn profiles_logs_connections_and_rule_hits_are_served() {
        let (dir, core, flag) = instance();
        let _server = started(&core, &flag);
        core.save_profile_as("work").unwrap();
        let Ok(Reply::Profiles { active, profiles }) = ask(dir.path(), Request::ListProfiles)
        else {
            panic!("profiles");
        };
        assert_eq!(profiles.len(), 1);
        assert_eq!(active.as_deref(), Some(profiles[0].id.as_str()));
        let id = profiles[0].id.clone();
        assert!(matches!(
            ask(dir.path(), Request::SwitchProfile { id }),
            Ok(Reply::Ack)
        ));
        core.telemetry.mem_logs().push(
            proxyfilter_core::MemLogLevel::Info,
            proxyfilter_core::MemLogCategory::Engine,
            "test",
            "hello",
        );
        let Ok(Reply::Logs { entries, .. }) = ask(dir.path(), Request::LogTail { limit: 5 }) else {
            panic!("logs");
        };
        assert!(entries.len() <= 5 && entries.iter().any(|e| e.message == "hello"));
        // A huge limit is clamped, not honoured.
        assert!(matches!(
            ask(dir.path(), Request::LogTail { limit: usize::MAX }),
            Ok(Reply::Logs { .. })
        ));
        assert!(matches!(
            ask(dir.path(), Request::Connections { limit: usize::MAX }),
            Ok(Reply::Connections(_))
        ));
        assert!(matches!(
            ask(dir.path(), Request::RuleHits),
            Ok(Reply::RuleHits(_))
        ));
    }

    #[test]
    fn reload_applies_the_file_and_refuses_a_damaged_one() {
        let (dir, core, flag) = instance();
        let _server = started(&core, &flag);
        let before = core.config_revision();
        assert!(matches!(
            ask(dir.path(), Request::ReloadConfig),
            Ok(Reply::Ack)
        ));
        assert!(core.config_revision() > before);
        std::fs::write(dir.path().join("config.toml"), "this is = [not valid").unwrap();
        let revision = core.config_revision();
        assert!(matches!(
            ask(dir.path(), Request::ReloadConfig),
            Err(Failure::Remote { .. })
        ));
        assert_eq!(core.config_revision(), revision);
    }

    #[test]
    fn shutdown_is_acknowledged_then_signalled() {
        let (dir, core, flag) = instance();
        let _server = started(&core, &flag);
        assert!(matches!(ask(dir.path(), Request::Shutdown), Ok(Reply::Ack)));
        let deadline = Instant::now() + Duration::from_secs(5);
        while !flag.load(Ordering::Acquire) {
            assert!(Instant::now() < deadline, "shutdown callback never ran");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn two_instances_in_different_dirs_do_not_cross_talk() {
        let (dir_a, core_a, flag_a) = instance();
        let (dir_b, core_b, flag_b) = instance();
        let _a = started(&core_a, &flag_a);
        let _b = started(&core_b, &flag_b);
        core_a.stop_engine().unwrap();
        assert_eq!(
            status(dir_a.path(), QUERY_TIMEOUT).unwrap().listener,
            ListenerState::Stopped
        );
        assert_eq!(
            status(dir_b.path(), QUERY_TIMEOUT).unwrap().listener,
            ListenerState::Running
        );
    }

    #[test]
    fn a_directory_with_no_instance_is_unreachable_with_a_stable_code() {
        let dir = tempfile::tempdir().unwrap();
        let failure = status(dir.path(), QUERY_TIMEOUT).unwrap_err();
        assert_eq!(failure.code(), codes::UNREACHABLE);
        assert_eq!(failure.problem().code(), codes::UNREACHABLE);
        assert_eq!(exit_status(&failure.code()), 3);
    }

    #[test]
    fn exit_statuses_follow_the_code_family() {
        assert_eq!(exit_status(codes::UNREACHABLE), 3);
        assert_eq!(exit_status(codes::TIMEOUT), 4);
        assert_eq!(exit_status(codes::PEER_REJECTED), 5);
        assert_eq!(exit_status(codes::VERSION), 6);
        assert_eq!(exit_status(codes::PROTOCOL), 6);
        assert_eq!(exit_status(codes::COMMAND_FAILED), 7);
        assert_eq!(exit_status("PF1105"), 1);
    }

    #[test]
    fn ipc_diagnostics_are_localized_in_every_locale() {
        use crate::i18n::{self, Locale};
        for problem in [
            UNREACHABLE,
            TIMEOUT,
            PROTOCOL,
            VERSION,
            PEER_REJECTED,
            FAILED,
            BUSY,
        ] {
            for locale in Locale::ALL {
                let text = i18n::with_locale(locale, || problem.text());
                assert!(!text.is_empty() && !text.starts_with("ipc."));
            }
        }
    }
}
