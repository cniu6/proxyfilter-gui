//! What the page may ask: the same operations the window performs, by name.
//!
//! Anything that runs programs, reads folders of this computer, installs
//! services or handles the encryption passphrase is answered only to a browser
//! on this computer, never to one that came over the network.

#[cfg(any(feature = "desktop", feature = "web-shell"))]
use crate::core::shared::b64;
use crate::core::update::{Asset, Check, Download, Fault, Kind, Transfer, UpdateRoute};
use crate::core::{
    shared::{DnsStatsWire, HostFacts, Mirror, MirrorOptions, StartupMirror},
    AppCommand, UnifiedCore,
};
use crate::problem::Problem;
use anyhow::{anyhow, ensure, Context, Result};
use parking_lot::Mutex;
use proxyfilter_core::{AppConfig, EngineMode};
use proxyfilter_engine::{Dependency, PackageManager};
use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::net::IpAddr;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Re-read the OS accent color at most this often while polling mirrors.
const ACCENT_CHECK_INTERVAL: Duration = Duration::from_secs(10);

/// Files of the window itself that the page reads and writes on this computer.
const UI_FILES: [&str; 2] = ["ui_prefs.toml", "profile_order.json"];
/// Newest log lines sent with each look; the page shows no more.
const LOG_LINES: usize = 2000;
const MAX_UI_FILE: usize = 256 * 1024;

/// What a browser may still ask when this process has more rights than the
/// accounts that can write its data folder (the boot service, or `sudo` on a
/// user's profile). The console's token is kept in that folder, so whoever can
/// write it can sign in; nothing here runs a program the caller supplies, or
/// opens a file it can point elsewhere. A new method stays refused until added.
const SHARED_FOLDER_METHODS: &[&str] = &[
    "mirror",
    "submit",
    "start_engine",
    "switch_engine",
    "set_strict",
    "select_system_proxy",
    "save_preferences",
    "clear_logs",
    "clear_memory_logs",
    "push_memory_log",
    "record_journal",
    "dismiss_recovery_notice",
    "read_profile_toml",
    "list_profiles",
    "switch_profile",
    "rename_profile",
    "duplicate_profile",
    "delete_profile",
    "save_profile_as",
    "save_profile_toml",
    "apply_profile_toml",
    "create_profile_from_toml",
    "import_profile",
    "export_bundle",
    "import_bundle",
    "probe_all_nodes",
    "probe_nodes_udp",
    "refresh_node_ips",
    "trial_chain",
    "refresh_draft_exit",
    "draft_view",
    "relocate_servers",
    "refresh_own_ips",
    "lookup_ip",
    "check_exit_ip",
    "resolve_host",
    "check_port",
    "check_release",
    "connections",
    "running_processes",
    "process_nodes",
    "lookup_process",
    "interfaces",
    "probe_host",
    "host_compat",
    "assess_engine",
    "engines",
    "missing_dependencies",
    "install_script",
    "terminal_command",
    "can_run_as_root",
    "dns_stats",
    "independent_statuses",
    "autostart_enabled",
    "service_status",
    "service_enabled",
    "service_pending_changes",
    "service_manual_command",
    "service_uninstall_command",
    "read_ui_file",
    "write_ui_file",
    "scripts_load",
    "scripts_results",
];

/// Live state for a local browser-initiated OS elevation handshake.
#[derive(Clone, Debug, serde::Serialize)]
struct ElevationJobState {
    generation: u64,
    phase: &'static str,
    reason: Option<String>,
}

impl Default for ElevationJobState {
    fn default() -> Self {
        Self {
            generation: 0,
            phase: "idle",
            reason: None,
        }
    }
}

/// State the page needs that no window holds.
#[derive(Default)]
pub(crate) struct PageState {
    /// Answer only `SHARED_FOLDER_METHODS`.
    restricted: bool,
    wifi: Mutex<Option<crate::core::wifi::WifiController>>,
    codes: Mutex<std::collections::BTreeSet<&'static str>>,
    update: Mutex<Update>,
    elevation: Arc<Mutex<ElevationJobState>>,
    /// Cached host facts plus when the OS accent was last sampled.
    host_cache: Mutex<Option<HostCache>>,
}

struct HostCache {
    facts: HostFacts,
    accent_at: Instant,
    last_sent_accent: Option<[u32; 2]>,
    last_sent_elevated: bool,
}

/// An update the page asked for, downloaded and installed here.
#[derive(Default)]
struct Update {
    /// What the last check found. The page cannot name another download.
    offered: Option<Asset>,
    transfer: Arc<Transfer>,
    job: Option<tokio::task::JoinHandle<Downloaded>>,
    ready: Option<Download>,
}

type Downloaded = std::result::Result<(Download, UpdateRoute), Fault>;

impl PageState {
    pub(crate) fn new(restricted: bool) -> Self {
        Self {
            restricted,
            ..Self::default()
        }
    }

    /// Share the Host's already-running [`WifiController`] so the local GUI
    /// bridge and web console observe and mutate a single controller instance.
    #[cfg(feature = "desktop")]
    pub(crate) fn with_wifi(
        restricted: bool,
        wifi: Option<crate::core::wifi::WifiController>,
    ) -> Self {
        Self {
            restricted,
            wifi: Mutex::new(wifi),
            ..Self::default()
        }
    }

    /// The journal takes only fixed codes, so each one the page names is kept
    /// once, and only if it has the shape of one.
    fn code(&self, raw: &str) -> Option<&'static str> {
        let digits = raw.strip_prefix("PF")?;
        if digits.len() != 4 || !digits.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let mut codes = self.codes.lock();
        if let Some(known) = codes.get(raw) {
            return Some(known);
        }
        if codes.len() >= 256 {
            return None;
        }
        let known: &'static str = Box::leak(raw.to_owned().into_boxed_str());
        codes.insert(known);
        Some(known)
    }
}

fn arg<T: DeserializeOwned>(params: &Value, index: usize) -> Result<T> {
    let value = match params {
        Value::Array(list) => list.get(index).cloned().unwrap_or(Value::Null),
        single if index == 0 => single.clone(),
        _ => Value::Null,
    };
    serde_json::from_value(value).context("parameter")
}

fn value(of: impl serde::Serialize) -> Result<Value> {
    Ok(serde_json::to_value(of)?)
}

/// Only for a browser on the computer itself.
fn require_local(local: bool) -> Result<()> {
    ensure!(local, Problem::new(crate::i18n::web::local_only, "PF1112"));
    Ok(())
}

#[derive(Serialize)]
struct OkEnvelope<T> {
    ok: T,
}

#[derive(Serialize)]
struct ErrorEnvelope<'a> {
    error: ErrorBody<'a>,
}

#[derive(Serialize)]
struct ErrorBody<'a> {
    code: &'a str,
    text: &'a str,
}

fn ok_json<T: Serialize>(value: T) -> Result<String> {
    Ok(serde_json::to_string(&OkEnvelope { ok: value })?)
}

fn err_json(error: &anyhow::Error) -> String {
    let problem = Problem::from_error(error);
    serde_json::to_string(&ErrorEnvelope {
        error: ErrorBody {
            code: problem.code(),
            text: problem.text(),
        },
    })
    .unwrap_or_else(|_| r#"{"error":{"code":"PF0000","text":""}}"#.to_owned())
}

pub(crate) fn answer(
    core: &std::sync::Arc<UnifiedCore>,
    page: &PageState,
    method: &str,
    params: &Value,
    local: bool,
) -> Option<Value> {
    Some(match run(core, page, method, params, local)? {
        Ok(found) => json!({ "ok": found }),
        Err(error) => {
            let problem = Problem::from_error(&error);
            json!({ "error": { "code": problem.code(), "text": problem.text() } })
        }
    })
}

/// Fast path that serializes hot read RPCs directly to JSON without building
/// an intermediate `serde_json::Value` tree.
pub(crate) fn answer_json(
    core: &std::sync::Arc<UnifiedCore>,
    page: &PageState,
    method: &str,
    params: &Value,
    local: bool,
) -> Option<String> {
    if page.restricted && !SHARED_FOLDER_METHODS.contains(&method) {
        let error: anyhow::Error =
            Problem::new(crate::i18n::web::service_restricted, "PF1113").into();
        return Some(err_json(&error));
    }
    let direct: Option<Result<String>> = match method {
        "mirror" => Some((|| {
            let known = arg::<u64>(params, 0)?;
            let known_logs = arg::<Option<(u64, u64, usize)>>(params, 1)?;
            let opts = arg::<Option<MirrorOptions>>(params, 2)
                .ok()
                .flatten()
                .unwrap_or_default();
            ok_json(mirror(core, page, known, known_logs, opts, local)?)
        })()),
        "host_compat" => Some(ok_json(proxyfilter_engine::probe_host_compat(Some(
            &core.data_dir,
        )))),
        "connections" => Some(proxyfilter_engine::list_system_connections().and_then(ok_json)),
        "running_processes" => Some(ok_json(proxyfilter_engine::list_running_processes())),
        "process_nodes" => Some(ok_json(proxyfilter_engine::list_process_nodes())),
        "interfaces" => Some(proxyfilter_engine::try_list_system_interfaces().and_then(ok_json)),
        "list_profiles" => Some(core.list_profiles().and_then(ok_json)),
        _ => None,
    };
    if let Some(res) = direct {
        return Some(res.unwrap_or_else(|error| err_json(&error)));
    }
    answer(core, page, method, params, local).map(|value| value.to_string())
}

fn mirror(
    core: &UnifiedCore,
    page: &PageState,
    known: u64,
    known_logs: Option<(u64, u64, usize)>,
    opts: MirrorOptions,
    local: bool,
) -> Result<Mirror> {
    let (revision, config_json, ids, exit_ids, port_ids, forward_ids, main_address) = {
        let cfg = core.config.read();
        let revision = core.config_revision();
        let config_json = (revision != known)
            .then(|| serde_json::to_string(&*cfg))
            .transpose()?;
        let ids: Vec<String> = cfg.proxies.iter().map(|node| node.id.clone()).collect();
        let mut exit_ids = ids.clone();
        exit_ids.extend(cfg.proxy_chains.iter().map(|chain| chain.id.clone()));
        let port_ids: Vec<String> = cfg.proxy_ports.iter().map(|port| port.id.clone()).collect();
        let forward_ids: Vec<String> = cfg.port_forwards.iter().map(|fwd| fwd.id.clone()).collect();
        let main_address = core.main_address(&cfg);
        (
            revision,
            config_json,
            ids,
            exit_ids,
            port_ids,
            forward_ids,
            main_address,
        )
    };
    let port_stats = port_ids
        .into_iter()
        .map(|id| {
            let stats = core.port_stats(&id);
            (id, stats)
        })
        .collect();
    let forward_stats = forward_ids
        .into_iter()
        .map(|id| {
            let stats = core.forward_stats(&id);
            (id, stats)
        })
        .collect();
    let probe_status = ids
        .iter()
        .filter_map(|id| Some((id.clone(), core.probe_status(id)?)))
        .collect();
    let udp_probe = ids
        .iter()
        .filter_map(|id| Some((id.clone(), core.udp_probe_state(id)?)))
        .collect();
    let node_server_ips = ids
        .iter()
        .map(|id| (id.clone(), core.node_server_ips(id)))
        .collect::<HashMap<_, _>>();
    let node_ips = exit_ids
        .iter()
        .map(|id| (id.clone(), core.node_ips(id)))
        .collect::<HashMap<_, _>>();
    let own_ips = core.own_ips();
    let ip_lookup = core.ip_lookup();
    let lookup_ip = match &ip_lookup {
        crate::core::shared::LookupState::Found(found) => Some(found.ip),
        _ => None,
    };
    // Every address shown beside a node, under the machine's own public IP, or in manual lookup.
    let places = node_server_ips
        .values()
        .flat_map(|(v4, v6)| [v4.map(IpAddr::V4), v6.map(IpAddr::V6)])
        .chain(
            node_ips
                .values()
                .flat_map(|ips| [ips.v4.map(IpAddr::V4), ips.v6.map(IpAddr::V6)]),
        )
        .chain([own_ips.v4, own_ips.v6, lookup_ip])
        .flatten()
        .map(|ip| (ip, core.ip_place(ip)))
        .collect::<HashMap<_, _>>();
    let (logs, log_delta) = if let Some((since_seq, clears, used)) = opts.logs_since {
        match core
            .telemetry
            .mem_logs()
            .delta_since(since_seq, clears, used, LOG_LINES)
        {
            None => (None, None),
            Some(Ok(delta)) => (None, Some(delta)),
            Some(Err(full)) => (Some(full), None),
        }
    } else {
        let log_version = core.telemetry.mem_logs().version();
        let full = (known_logs != Some(log_version))
            .then(|| core.telemetry.mem_logs().snapshot("", None, LOG_LINES));
        (full, None)
    };
    let host = host_for_mirror(core, page, opts.want_host.unwrap_or(true));
    let dns_stats = proxyfilter_engine::dns::current().map(|dns| {
        let s = dns.stats();
        DnsStatsWire {
            queries: s.queries,
            fake_answers: s.fake_answers,
            forwarded: s.forwarded,
            upstream_errors: s.upstream_errors,
            fail_closed: s.fail_closed,
            pool_mappings: s.pool.mappings,
            pool_capacity: s.pool.capacity,
        }
    });
    let startup = opts
        .want_startup
        .unwrap_or(false)
        .then(|| build_startup_mirror(core, page));
    let conn_limit = opts
        .connections
        .unwrap_or(crate::core::shared::CONNECTIONS_SENT);
    Ok(Mirror {
        host,
        revision,
        config: config_json,
        encrypted: core.is_encrypted(),
        preferences: core.preferences(),
        engine_status: core.engine_status(),
        display_status: core.display_status(),
        command_state: core.command_state(),
        main_address,
        main_listener_running: core.main_listener_running(),
        active_profile: core.active_profile(),
        system_port: core.system_port_id(),
        system_proxy_applied: core.is_os_system_proxy_applied(),
        running_ports: core.running_ports(),
        port_stats,
        forward_stats,
        strict: core.strict_status(),
        recovery_notice: core.has_recovery_notice(),
        diagnostic: core.diagnostic(),
        journal_available: core.journal().available(),
        telemetry: core.telemetry.snapshot(conn_limit),
        logs,
        log_delta,
        dns_stats,
        startup,
        hits: core.rule_engine.hit_snapshot(),
        default_hits: core.rule_engine.default_hit_count(),
        loop_diagnostics: core.loop_guard.diagnostics(),
        probe_running: core.any_probe_running(),
        probe_status,
        udp_probe,
        node_server_ips,
        node_ip_problems: exit_ids
            .iter()
            .filter_map(|id| Some((id.clone(), core.node_ip_problem(id)?)))
            .collect(),
        node_ips,
        own_ips,
        ip_lookup,
        places,
        exit_check: core.exit_ip(),
        web_settings: core.web_settings().public(local),
        web_status: core.web_status(),
    })
}

fn read_ui_file_optional(core: &UnifiedCore, page: &PageState, name: &str) -> Option<String> {
    let path = ui_file(core, name).ok()?;
    let read = if page.restricted {
        read_plain_file(&path)
    } else {
        std::fs::read_to_string(&path)
    };
    read.ok()
}

fn build_startup_mirror(core: &UnifiedCore, page: &PageState) -> StartupMirror {
    StartupMirror {
        engines: core.engine_descriptors(),
        host_compat: proxyfilter_engine::probe_host_compat(Some(&core.data_dir)),
        ui_prefs: read_ui_file_optional(core, page, "ui_prefs.toml"),
        profile_order: read_ui_file_optional(core, page, "profile_order.json"),
        autostart: crate::service::sign_in_entry(),
        service_status: format!("{:?}", crate::service::query_status()),
        profiles: core.list_profiles().unwrap_or_default(),
    }
}

fn host_for_mirror(core: &UnifiedCore, page: &PageState, force: bool) -> Option<HostFacts> {
    let mut cache = page.host_cache.lock();
    let now = Instant::now();
    if let Some(entry) = cache.as_mut() {
        let mut changed = false;
        if now.duration_since(entry.accent_at) >= ACCENT_CHECK_INTERVAL {
            entry.accent_at = now;
            let next_accent = system_accent();
            if next_accent != entry.facts.accent {
                entry.facts.accent = next_accent;
            }
        }
        let elevated = proxyfilter_engine::is_process_elevated();
        if elevated != entry.facts.elevated {
            entry.facts.elevated = elevated;
        }
        if entry.facts.accent != entry.last_sent_accent
            || entry.facts.elevated != entry.last_sent_elevated
        {
            changed = true;
        }
        if force || changed {
            entry.last_sent_accent = entry.facts.accent;
            entry.last_sent_elevated = entry.facts.elevated;
            return Some(entry.facts.clone());
        }
        return None;
    }
    let facts = host(core);
    let entry = HostCache {
        last_sent_accent: facts.accent,
        last_sent_elevated: facts.elevated,
        facts,
        accent_at: now,
    };
    let out = entry.facts.clone();
    *cache = Some(entry);
    Some(out)
}

fn system_accent() -> Option<[u32; 2]> {
    #[cfg(feature = "desktop")]
    {
        crate::ui::accent::system(false)
            .zip(crate::ui::accent::system(true))
            .map(Into::into)
    }
    #[cfg(not(feature = "desktop"))]
    {
        None
    }
}

fn host(core: &UnifiedCore) -> HostFacts {
    HostFacts {
        os: std::env::consts::OS.to_owned(),
        elevated: proxyfilter_engine::is_process_elevated(),
        #[cfg(feature = "desktop")]
        memory_trim: crate::system::supports_memory_trim(),
        #[cfg(not(feature = "desktop"))]
        memory_trim: false,
        variable_font: std::env::var_os("SystemRoot").is_some_and(|root| {
            std::path::Path::new(&root)
                .join("Fonts")
                .join("SegUIVar.ttf")
                .is_file()
        }),
        locale: sys_locale::get_locale(),
        #[cfg(any(feature = "desktop", all(windows, feature = "web-shell")))]
        tray: crate::tray::tray_supported(),
        #[cfg(not(any(feature = "desktop", all(windows, feature = "web-shell"))))]
        tray: false,
        accent: system_accent(),
        exe: crate::core::cli_cmd::current_exe_display(),
        data_dir: core.data_dir.clone(),
        default_data_dir: crate::core::cli::default_data_dir(),
        has_desktop_window: cfg!(feature = "desktop"),
        manual_install_command: crate::service::manual_install_command(&core.data_dir),
        manual_uninstall_command: crate::service::manual_uninstall_command(&core.data_dir),
    }
}

fn run(
    core: &std::sync::Arc<UnifiedCore>,
    page: &PageState,
    method: &str,
    params: &Value,
    local: bool,
) -> Option<Result<Value>> {
    let done = |result: Result<()>| result.and_then(|()| value(()));
    if page.restricted && !SHARED_FOLDER_METHODS.contains(&method) {
        return Some(Err(Problem::new(
            crate::i18n::web::service_restricted,
            "PF1113",
        )
        .into()));
    }
    Some(match method {
        "mirror" => (|| {
            let known = arg::<u64>(params, 0)?;
            let known_logs = arg::<Option<(u64, u64, usize)>>(params, 1)?;
            let opts = arg::<Option<MirrorOptions>>(params, 2)
                .ok()
                .flatten()
                .unwrap_or_default();
            mirror(core, page, known, known_logs, opts, local).and_then(value)
        })(),

        // The routing profile and the listener.
        "submit" => submit(core, params),
        "start_engine" => done(core.start_engine()),
        "switch_engine" => {
            arg::<EngineMode>(params, 0).and_then(|mode| done(core.switch_engine(mode)))
        }
        "set_strict" => arg::<bool>(params, 0).and_then(|on| done(core.set_strict(on))),
        "select_system_proxy" => {
            (|| done(core.select_system_proxy(arg(params, 0)?, arg(params, 1)?, arg(params, 2)?)))()
        }
        "save_preferences" => arg::<proxyfilter_core::Preferences>(params, 0).and_then(|prefs| {
            let lang = prefs.language;
            core.save_preferences(prefs).and_then(|()| {
                // Keep the host tray menu language aligned with saved preferences.
                crate::i18n::activate(lang);
                value(())
            })
        }),
        "clear_logs" => done(core.clear_logs()),
        "clear_memory_logs" => {
            core.telemetry.mem_logs().clear();
            value(())
        }
        // The page's own "exit" button.
        "quit" => require_local(local).and_then(|()| {
            #[cfg(feature = "desktop")]
            if crate::tray::request_exit() {
                return value(());
            }
            core.request_exit();
            value(())
        }),
        "push_memory_log" => (|| {
            core.telemetry.mem_logs().push_once(
                proxyfilter_core::MemLogLevel::Error,
                proxyfilter_core::MemLogCategory::Error,
                &arg::<String>(params, 0)?,
                &arg::<String>(params, 1)?,
            );
            value(())
        })(),
        "record_journal" => arg::<String>(params, 0).and_then(|code| {
            if let Some(code) = page.code(&code) {
                core.journal().record(code);
            }
            value(())
        }),
        "dismiss_recovery_notice" => {
            core.dismiss_recovery_notice();
            value(())
        }

        // Saved profiles.
        "read_profile_toml" => arg::<Option<String>>(params, 0)
            .and_then(|id| core.read_profile_toml(id.as_deref()))
            .and_then(value),
        "list_profiles" => core.list_profiles().and_then(value),
        "switch_profile" => arg::<String>(params, 0)
            .and_then(|id| core.switch_profile(&id))
            .and_then(|report| value(report.backup_name)),
        "rename_profile" => {
            (|| done(core.rename_profile(&arg::<String>(params, 0)?, &arg::<String>(params, 1)?)))()
        }
        "duplicate_profile" => (|| {
            value(core.duplicate_profile(&arg::<String>(params, 0)?, &arg::<String>(params, 1)?)?)
        })(),
        "delete_profile" => arg::<String>(params, 0).and_then(|id| done(core.delete_profile(&id))),
        "save_profile_as" => arg::<String>(params, 0)
            .and_then(|name| core.save_profile_as(&name))
            .and_then(value),
        "save_profile_toml" => (|| {
            value(core.save_profile_toml(&arg::<String>(params, 0)?, &arg::<String>(params, 1)?)?)
        })(),
        "apply_profile_toml" => arg::<String>(params, 0)
            .and_then(|raw| core.apply_profile_toml(&raw))
            .and_then(value),
        "create_profile_from_toml" => {
            (|| {
                value(core.create_profile_from_toml(
                    &arg::<String>(params, 0)?,
                    &arg::<String>(params, 1)?,
                )?)
            })()
        }
        "import_profile" => {
            (|| value(core.import_profile(&arg::<String>(params, 0)?, arg(params, 1)?)?))()
        }
        "export_bundle" => arg::<String>(params, 0)
            .and_then(|prefs| core.export_bundle(prefs))
            .and_then(value),
        "import_bundle" => arg::<String>(params, 0)
            .and_then(|raw| done(core.import_bundle(proxyfilter_core::decode_bundle(&raw)?))),

        // Passphrases stay on this computer.
        "enable_encryption" => require_local(local)
            .and_then(|()| done(core.enable_encryption(&arg::<String>(params, 0)?))),
        "disable_encryption" => require_local(local)
            .and_then(|()| done(core.disable_encryption(&arg::<String>(params, 0)?))),
        "change_passphrase" => require_local(local).and_then(|()| {
            done(core.change_passphrase(&arg::<String>(params, 0)?, &arg::<String>(params, 1)?))
        }),

        // Checks the user starts.
        "probe_all_nodes" => arg::<Vec<String>>(params, 0)
            .and_then(|ids| core.probe_all_nodes(&ids))
            .and_then(value),
        "probe_nodes_udp" => arg::<Vec<String>>(params, 0)
            .and_then(|ids| core.probe_nodes_udp(&ids))
            .and_then(value),
        "refresh_node_ips" => arg::<Vec<String>>(params, 0)
            .and_then(|ids| core.refresh_node_ips(&ids))
            .and_then(value),
        "trial_chain" => (|| {
            let hops = arg::<Vec<String>>(params, 0)?;
            done(core.trial_chain(&hops, arg(params, 1)?))
        })(),
        "refresh_draft_exit" => {
            arg::<Vec<String>>(params, 0).and_then(|hops| done(core.refresh_draft_exit(&hops)))
        }
        "draft_view" => arg::<Vec<String>>(params, 0).and_then(|hops| {
            let (exit, problem) = core.draft_exit(&hops);
            let places = [exit.v4.map(IpAddr::V4), exit.v6.map(IpAddr::V6)]
                .into_iter()
                .flatten()
                .map(|ip| (ip, core.ip_place(ip)))
                .collect();
            value(crate::core::shared::DraftView {
                layers: core.chain_trial(&hops),
                exit,
                problem,
                places,
            })
        }),
        "relocate_servers" => {
            arg::<Vec<String>>(params, 0).and_then(|ids| done(core.relocate_servers(&ids)))
        }
        "refresh_own_ips" => done(core.refresh_own_ips()),
        "lookup_ip" => arg::<String>(params, 0).and_then(|raw| done(core.lookup_ip(&raw))),
        "check_exit_ip" => done(core.check_exit_ip()),
        "resolve_host" => arg::<String>(params, 0).and_then(|host| {
            let task = core.resolve_host(host)?;
            value(core.wait(task)?)
        }),
        "check_port" => (|| {
            let task = core.check_port(arg(params, 0)?, arg(params, 1)?)?;
            value(core.wait(task)?)
        })(),
        "check_release" => arg::<String>(params, 0).and_then(|proxy| {
            let found = core.wait(core.check_release(proxy))?;
            page.update.lock().offered = match &found {
                Ok((Check::Available(release), _)) => release.asset.clone(),
                _ => None,
            };
            value(found.map_err(Fault::wire))
        }),

        "close_connections" => {
            arg::<Vec<u64>>(params, 0).and_then(|ids| value(core.telemetry.close_connections(&ids)))
        }
        "close_process_connections" => arg::<u32>(params, 0)
            .and_then(|pid| value(core.telemetry.close_process_connections(pid))),
        "conn_history_snapshot" => (|| {
            let query: String = arg(params, 0)?;
            let state: Option<proxyfilter_core::ConnectionState> = arg(params, 1)?;
            let proto: Option<proxyfilter_core::TransportProtocol> = arg(params, 2)?;
            let limit: usize = arg(params, 3)?;
            value(
                core.telemetry
                    .conn_history()
                    .snapshot(&query, state, proto, limit.min(2000)),
            )
        })(),
        "conn_history_set_recording" => arg::<bool>(params, 0).and_then(|on| {
            core.telemetry.conn_history().set_recording(on);
            value(())
        }),
        "conn_history_set_ttl" => arg::<u64>(params, 0).and_then(|secs| {
            core.telemetry.conn_history().set_ttl_secs(secs);
            value(())
        }),
        "conn_history_clear" => {
            core.telemetry.conn_history().clear();
            value(())
        }
        "rule_data_status" => {
            let to_ms = |t: Option<std::time::SystemTime>| {
                t.and_then(|at| at.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|d| d.as_millis() as u64)
            };
            let status = core.rule_data_status();
            let urls: Vec<String> = core
                .config
                .read()
                .rule_lists
                .iter()
                .map(|l| l.url.clone())
                .collect();
            let mut lists_ms = HashMap::new();
            for url in urls {
                if let Some(ms) = to_ms(core.rule_list_updated(&url)) {
                    lists_ms.insert(url, ms);
                }
            }
            value(crate::core::shared::RuleDataStatusWire {
                geosite_ms: to_ms(status.geosite),
                geoip_ms: to_ms(status.geoip),
                lists_ms,
            })
        }
        "forget_rule_list" => require_local(local).and_then(|()| {
            core.forget_rule_list(&arg::<String>(params, 0)?);
            value(())
        }),
        "download_geo_data" => require_local(local).and_then(|()| {
            let proxy: String = arg(params, 0)?;
            let task = core.download_geo_data(proxy);
            let res = core
                .wait(task)
                .map_err(|_| crate::core::rule_data::RuleDataFault::Network);
            value(res.and_then(|inner| inner))
        }),
        "download_rule_list" => require_local(local).and_then(|()| {
            let url: String = arg(params, 0)?;
            let proxy: String = arg(params, 1)?;
            let task = core.download_rule_list(url, proxy);
            let res = core
                .wait(task)
                .map_err(|_| crate::core::rule_data::RuleDataFault::Network);
            value(res.and_then(|inner| inner))
        }),

        // Questions about this computer.
        "connections" => proxyfilter_engine::list_system_connections().and_then(value),
        "running_processes" => value(proxyfilter_engine::list_running_processes()),
        "process_nodes" => value(proxyfilter_engine::list_process_nodes()),
        "lookup_process" => {
            arg(params, 0).and_then(|pid| value(proxyfilter_engine::lookup_process(pid)))
        }
        "interfaces" => proxyfilter_engine::try_list_system_interfaces().and_then(value),
        "probe_host" => value(proxyfilter_engine::probe_host(Some(&core.data_dir))),
        "host_compat" => value(proxyfilter_engine::probe_host_compat(Some(&core.data_dir))),
        "assess_engine" => (|| {
            let mode = arg::<EngineMode>(params, 0)?;
            let elevated = arg::<Option<bool>>(params, 1).ok().flatten();
            let mut env = proxyfilter_engine::probe_host(Some(&core.data_dir));
            if let Some(elevated) = elevated {
                env.is_elevated = elevated;
            }
            value(proxyfilter_engine::assess_engine(mode, &env))
        })(),
        "engines" => value(core.engine_descriptors()),
        "missing_dependencies" => {
            let env = proxyfilter_engine::probe_host(Some(&core.data_dir));
            value(proxyfilter_engine::missing_dependencies(&env))
        }
        "install_script" => (|| {
            let missing: Vec<Dependency> = arg(params, 0)?;
            let manager: Option<PackageManager> = arg(params, 1)?;
            // The page cannot look for a package manager; this computer can.
            let manager = manager.or_else(PackageManager::detect);
            value(proxyfilter_engine::install_script(&missing, manager))
        })(),
        "terminal_command" => (|| {
            value(proxyfilter_engine::terminal_command(
                &arg::<String>(params, 0)?,
                arg(params, 1)?,
            ))
        })(),
        "can_run_as_root" => {
            arg(params, 0).and_then(|elevated| value(proxyfilter_engine::can_run_as_root(elevated)))
        }
        // The command is built here from what is missing, never taken from
        // the page.
        "start_install" => require_local(local).and_then(|()| {
            let env = proxyfilter_engine::probe_host(Some(&core.data_dir));
            let script: String = arg(params, 0)?;
            let elevated: bool = arg(params, 1)?;
            let manager = PackageManager::detect();
            let expected = proxyfilter_engine::install_script(
                &proxyfilter_engine::missing_dependencies(&env),
                manager,
            );
            ensure!(expected.as_deref() == Some(script.as_str()), "script");
            value(proxyfilter_engine::start_install(&script, elevated))
        }),
        "install_progress" => {
            require_local(local).and_then(|()| value(proxyfilter_engine::install_progress()))
        }
        "dns_stats" => value(proxyfilter_engine::dns::current().map(|dns| {
            let s = dns.stats();
            json!({
                "queries": s.queries,
                "fake_answers": s.fake_answers,
                "forwarded": s.forwarded,
                "upstream_errors": s.upstream_errors,
                "fail_closed": s.fail_closed,
                "pool": { "mappings": s.pool.mappings, "capacity": s.pool.capacity },
            })
        })),

        // The window's own two small files.
        "read_ui_file" => arg::<String>(params, 0).and_then(|name| {
            let path = ui_file(core, &name)?;
            let read = if page.restricted {
                read_plain_file(&path)
            } else {
                std::fs::read_to_string(&path)
            };
            match read {
                Ok(text) => value(Some(text)),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => value(None::<String>),
                Err(error) => Err(error.into()),
            }
        }),
        "write_ui_file" => (|| {
            let path = ui_file(core, &arg::<String>(params, 0)?)?;
            let mut text: String = arg(params, 1)?;
            ensure!(text.len() <= MAX_UI_FILE, "size");
            if path.ends_with("ui_prefs.toml") {
                // Where the window stands is the window's to keep.
                let old = if page.restricted {
                    read_plain_file(&path)
                } else {
                    std::fs::read_to_string(&path)
                };
                text = keep_geometry(&old.unwrap_or_default(), &text);
            }
            if page.restricted {
                replace_file(&core.data_dir, &path, &text)?;
            } else {
                std::fs::write(path, text)?;
            }
            value(())
        })(),

        _ => {
            return wifi(core, page, method, params)
                .or_else(|| service(core, method, params, local))
                .or_else(|| system(core, method, params, local))
                .or_else(|| update(core, page, method, params, local))
                .or_else(|| scripts(core, method, params, local))
                .or_else(|| web_card(core, method, params, local))
                .or_else(|| elevation_rpc(core, page, method, params, local))
        }
    })
}

fn submit(core: &UnifiedCore, params: &Value) -> Result<Value> {
    let kind: String = arg(params, 0)?;
    let command = match kind.as_str() {
        "apply" => {
            let text: String = arg(params, 2)?;
            let config: AppConfig = serde_json::from_str(&text)?;
            AppCommand::Apply(Box::new(config))
        }
        "switch" => AppCommand::Switch(arg(params, 2)?),
        "start" => AppCommand::Start,
        "stop" => AppCommand::Stop,
        _ => return Err(anyhow!("command")),
    };
    let task = core.try_submit(command, arg(params, 1)?)?;
    value(core.wait(task)?)
}

/// Read a file that is nobody else's: a link there could name a file only this
/// process may read.
fn read_plain_file(path: &std::path::Path) -> std::io::Result<String> {
    use std::io::Read;
    let refused = || std::io::Error::from(std::io::ErrorKind::PermissionDenied);
    if !std::fs::symlink_metadata(path)?.is_file() {
        return Err(refused());
    }
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW);
    }
    let mut file = options.open(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if file.metadata()?.nlink() != 1 {
            return Err(refused());
        }
    }
    let mut text = String::new();
    file.read_to_string(&mut text)?;
    Ok(text)
}

/// Put a new file in place of `path`; a link there is replaced, not followed.
fn replace_file(dir: &std::path::Path, path: &std::path::Path, text: &str) -> std::io::Result<()> {
    use std::io::Write;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT_ID: AtomicU64 = AtomicU64::new(0);
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let mut staged_name = path
        .file_name()
        .map(std::ffi::OsString::from)
        .unwrap_or_else(|| std::ffi::OsString::from("file"));
    staged_name.push(format!(".{}-{}.new", std::process::id(), id));
    let staged = path.with_file_name(staged_name);
    let _ = std::fs::remove_file(&staged);
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&staged)?;
    let result = (|| {
        file.write_all(text.as_bytes())?;
        proxyfilter_core::config::give_to_folder_owner(&file, dir);
        drop(file);
        std::fs::rename(&staged, path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&staged);
    }
    result
}

fn keep_geometry(old: &str, new: &str) -> String {
    let geometry = |line: &&str| line.trim_start().starts_with("window_geometry");
    let mut kept: Vec<&str> = new.lines().filter(|line| !geometry(line)).collect();
    kept.extend(old.lines().filter(geometry));
    kept.join("\n") + "\n"
}

fn ui_file(core: &UnifiedCore, name: &str) -> Result<PathBuf> {
    ensure!(UI_FILES.contains(&name), "file");
    Ok(core.data_dir.join(name))
}

fn wifi(
    core: &UnifiedCore,
    page: &PageState,
    method: &str,
    params: &Value,
) -> Option<Result<Value>> {
    let what = method.strip_prefix("wifi.")?;
    let controller = page
        .wifi
        .lock()
        .get_or_insert_with(|| {
            crate::core::wifi::WifiController::new(&core.data_dir, core.loop_guard.clone())
        })
        .clone();
    let saved = |result: Result<(), crate::core::wifi::SaveError>| value(result);
    Some(match what {
        "look" => value((
            controller.status(),
            controller.snapshot(),
            controller.config(),
        )),
        "set_enabled" => arg(params, 0).and_then(|on| saved(controller.set_enabled(on))),
        "set_check_connectivity" => {
            arg(params, 0).and_then(|on| saved(controller.set_check_connectivity(on)))
        }
        "set_check_target" => {
            arg(params, 0).and_then(|target| saved(controller.set_check_target(target)))
        }
        "set_poll_secs" => arg(params, 0).and_then(|secs| saved(controller.set_poll_secs(secs))),
        "set_networks" => (|| {
            let adapter: String = arg(params, 0)?;
            saved(controller.set_networks(&adapter, arg(params, 1)?))
        })(),
        "test_connectivity" => {
            controller.test_connectivity();
            value(())
        }
        // A running window already keeps Wi-Fi connected; the page only does
        // so for the build that has no window.
        "tick" => {
            if !cfg!(feature = "desktop") {
                controller.tick();
            }
            value(())
        }
        "take_first_entry" => {
            controller.take_first_entry();
            value(())
        }
        "refresh" => {
            controller.refresh();
            value(())
        }
        "invalidate" => {
            controller.invalidate();
            value(())
        }
        "connect" => (|| {
            controller.connect(arg(params, 0)?, arg(params, 1)?);
            value(())
        })(),
        "disconnect" => arg(params, 0).and_then(|adapter| {
            controller.disconnect(adapter);
            value(())
        }),
        _ => return None,
    })
}

/// The background service that runs before sign-in.
fn service(core: &UnifiedCore, method: &str, params: &Value, local: bool) -> Option<Result<Value>> {
    use crate::service;
    Some(match method {
        "service_status" => value(format!("{:?}", service::query_status())),
        "service_enabled" => value(service::is_boot_service_enabled()),
        "service_pending_changes" => value(service::pending_changes(&core.data_dir)),
        "service_manual_command" => value(service::manual_install_command(&core.data_dir)),
        "service_uninstall_command" => value(service::manual_uninstall_command(&core.data_dir)),
        "autostart_enabled" => value(service::sign_in_entry()),
        "set_boot_start" => require_local(local).and_then(|()| {
            let done = service::set_boot_start(arg(params, 0)?, &core.data_dir);
            value(done.map_err(service::ServiceError::report)?)
        }),
        _ => return None,
    })
}

/// The parts that need system code of the builds with a window, their own or a
/// browser's; the command line build answers none of them, and the page then
/// shows the defaults.
#[cfg(any(feature = "desktop", feature = "web-shell"))]
fn system(core: &UnifiedCore, method: &str, params: &Value, local: bool) -> Option<Result<Value>> {
    use crate::system;
    let result = |result: std::io::Result<()>| result.map_err(anyhow::Error::from).and_then(value);
    Some(match method {
        // Only the program's own folder; the page cannot name another.
        "open_folder" => require_local(local).and_then(|()| {
            let folder: PathBuf = arg(params, 0)?;
            let canonical_data_dir = std::fs::canonicalize(&core.data_dir)?;
            let canonical_folder = std::fs::canonicalize(&folder)?;
            ensure!(
                canonical_folder.is_dir() && canonical_folder.starts_with(&canonical_data_dir),
                "folder"
            );
            // Explorer cannot open the `\\?\` form that canonicalize returns on
            // Windows, so hand it the path as asked.
            result(system::open_folder(&folder))
        }),
        "reveal_file" => require_local(local)
            .and_then(|()| result(system::reveal::reveal_file(&arg::<PathBuf>(params, 0)?))),
        // Asked through WinRT, which Windows 7 lacks: a program that so much
        // as names it does not start there.
        #[cfg(feature = "desktop")]
        "location_blocker" => value(system::location_blocker().map(|at| format!("{at:?}"))),
        #[cfg(feature = "desktop")]
        "request_location_access" => require_local(local)
            .and_then(|()| value(format!("{:?}", system::request_location_access()))),
        "open_location_privacy" => {
            require_local(local).and_then(|()| result(system::open_location_privacy()))
        }
        "inspect_program" => require_local(local).and_then(|()| {
            let found = system::programs::inspect(&arg::<PathBuf>(params, 0)?);
            value(found.map(program))
        }),
        "program_icon" => require_local(local).and_then(|()| {
            use system::icons::Raw;
            let mut path: String = arg(params, 0)?;
            if !path.contains(['\\', '/']) {
                path = system::icons::find_on_path(&path).unwrap_or(path);
            }
            value(system::icons::extract(&path).map(|icon| match icon {
                Raw::Bgra {
                    width,
                    height,
                    #[cfg_attr(not(feature = "desktop"), allow(unused_mut))]
                    mut pixels,
                } => {
                    #[cfg(feature = "desktop")]
                    {
                        if let Some(png) = encode_bgra_png(width, height, &mut pixels) {
                            return json!({ "png_b64": b64::encode(&png) });
                        }
                    }
                    json!({ "width": width, "height": height, "bgra_b64": b64::encode(&pixels) })
                }
                Raw::Png(bytes) => json!({ "png_b64": b64::encode(&bytes) }),
            }))
        }),
        // The page's chooser, in place of the file dialog.
        "list_folder" => require_local(local).and_then(|()| {
            let folder: Option<PathBuf> = arg(params, 0)?;
            let found = system::programs::list(folder.as_deref())?;
            value(json!({
                "path": found.path,
                "parent": found.parent,
                "folders": found.folders,
                "files": found.files,
                "truncated": found.truncated,
            }))
        }),
        "scan_programs" => require_local(local).and_then(|()| {
            let folder: PathBuf = arg(params, 0)?;
            let found = system::programs::scan(&folder, &Default::default())?;
            value(json!({
                "programs": found.programs.into_iter().map(program).collect::<Vec<_>>(),
                "truncated": found.truncated,
                "unreadable": found.unreadable,
            }))
        }),
        _ => return None,
    })
}

#[cfg(all(feature = "desktop", any(feature = "desktop", feature = "web-shell")))]
fn encode_bgra_png(width: u32, height: u32, pixels: &mut [u8]) -> Option<Vec<u8>> {
    use image::{codecs::png::PngEncoder, ColorType, ImageEncoder};
    if width == 0
        || height == 0
        || pixels.len()
            != (width as usize)
                .checked_mul(height as usize)?
                .checked_mul(4)?
    {
        return None;
    }
    for px_color in pixels.as_chunks_mut::<4>().0 {
        px_color.swap(0, 2);
    }
    let mut out = Vec::new();
    PngEncoder::new(&mut out)
        .write_image(pixels, width, height, ColorType::Rgba8.into())
        .ok()?;
    Some(out)
}

#[cfg(any(feature = "desktop", feature = "web-shell"))]
fn program(found: crate::system::programs::ProgramFile) -> Value {
    json!({
        "name": found.name,
        "path": found.path,
        "size": found.size,
        "helpers": found.helpers,
    })
}

#[cfg(not(any(feature = "desktop", feature = "web-shell")))]
fn system(_: &UnifiedCore, _: &str, _: &Value, _: bool) -> Option<Result<Value>> {
    None
}

/// Downloading and installing replace the program, so only this computer may
/// ask for them.
fn update(
    core: &UnifiedCore,
    page: &PageState,
    method: &str,
    params: &Value,
    local: bool,
) -> Option<Result<Value>> {
    Some(match method {
        "download_release" => require_local(local).and_then(|()| {
            let proxy: String = arg(params, 0)?;
            let preferred: Option<UpdateRoute> = arg(params, 1)?;
            let mut update = page.update.lock();
            let asset = update.offered.clone().context("nothing to download")?;
            if let Some(job) = update.job.take() {
                job.abort();
            }
            update.ready = None;
            update.transfer = Arc::default();
            let transfer = update.transfer.clone();
            update.job = Some(core.download_release(proxy, asset, preferred, transfer));
            value(())
        }),
        // How far it is, and how it ended once it has.
        "download_status" => require_local(local).and_then(|()| {
            let mut update = page.update.lock();
            let mut result = None;
            if update.job.as_ref().is_some_and(|job| job.is_finished()) {
                if let Some(job) = update.job.take() {
                    result = Some(match core.wait(job)? {
                        Ok((download, route)) => {
                            update.ready = Some(download);
                            Ok(route)
                        }
                        Err(fault) => Err(fault.wire()),
                    });
                }
            }
            let transfer = &update.transfer;
            value(json!({
                "done": transfer.received.load(Ordering::Relaxed),
                "speed": transfer.speed.load(Ordering::Relaxed),
                "left": transfer.left.load(Ordering::Relaxed),
                "route": transfer.route.lock().clone(),
                "result": result,
            }))
        }),
        "cancel_download" => require_local(local).and_then(|()| {
            let mut update = page.update.lock();
            if let Some(job) = update.job.take() {
                job.abort();
            }
            update.ready = None;
            value(())
        }),
        // A package an earlier download left is ready without another one.
        "kept_release" => require_local(local).and_then(|()| {
            let asset = page.update.lock().offered.clone();
            let asset = asset.context("nothing to download")?;
            let kept = core.wait(core.kept_release(asset))?;
            let found = kept.is_some();
            page.update.lock().ready = kept;
            value(found)
        }),
        "install_release" => require_local(local).and_then(|()| {
            let running: bool = arg(params, 0)?;
            let allow_portable_relaunch: bool = arg::<Option<bool>>(params, 1)
                .ok()
                .flatten()
                .unwrap_or(false);
            let download = page.update.lock().ready.take();
            let download = download.context("nothing to install")?;
            let installer =
                page.update.lock().offered.as_ref().map(|a| a.kind) == Some(Kind::Installer);
            // Browser sessions only relaunch after an installer; native desktop
            // GUI clients may also relaunch a replaced portable binary.
            let installed = core.wait(core.install_release(
                download,
                (installer || allow_portable_relaunch).then_some(running),
            ))?;
            value(installed.map_err(Fault::wire))
        }),
        _ => return None,
    })
}

/// Startup scripts run programs, so only this computer may change or run them.
fn scripts(core: &UnifiedCore, method: &str, params: &Value, local: bool) -> Option<Result<Value>> {
    use crate::core::startup_scripts as scripts;
    Some(match method {
        "scripts_load" => scripts::load_config(&core.data_dir).and_then(value),
        "scripts_results" => value(scripts::last_results()),
        "scripts_save" => require_local(local)
            .and_then(|()| value(scripts::save_config(&core.data_dir, &arg(params, 0)?)?)),
        "scripts_run" => require_local(local).and_then(|()| {
            let result = scripts::run_script_blocking(&arg(params, 0)?);
            scripts::record_result(result.clone());
            value(result)
        }),
        _ => return None,
    })
}

fn elevation_rpc(
    core: &std::sync::Arc<UnifiedCore>,
    page: &PageState,
    method: &str,
    params: &Value,
    local: bool,
) -> Option<Result<Value>> {
    Some(match method {
        "poll_elevation" => require_local(local).and_then(|()| {
            let snap = page.elevation.lock().clone();
            value(snap)
        }),
        "start_elevation" => require_local(local).and_then(|()| {
            let token: String = arg(params, 0)?;
            let target = crate::elevation::ElevationTarget::from_token(&token)
                .ok_or_else(|| anyhow!("invalid elevation target"))?;
            ensure!(
                !proxyfilter_engine::is_process_elevated(),
                "already elevated"
            );
            let gen = {
                let mut state = page.elevation.lock();
                if matches!(state.phase, "waiting_uac" | "verifying" | "verified") {
                    return value(state.generation);
                }
                state.generation = state.generation.wrapping_add(1);
                state.phase = "waiting_uac";
                state.reason = None;
                state.generation
            };
            #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
            {
                let data_dir = core.data_dir.clone();
                let shared = Arc::clone(&page.elevation);
                let core_weak = Arc::downgrade(core);
                std::thread::Builder::new()
                    .name("proxyfilter-web-elevate".into())
                    .spawn(move || {
                        use crate::elevation::{self, ChildState, UacLaunchOutcome};
                        use std::time::{Duration, Instant};
                        let set_phase = |phase: &'static str, reason: Option<String>| {
                            let mut st = shared.lock();
                            if st.generation == gen {
                                st.phase = phase;
                                st.reason = reason;
                            }
                        };
                        let nonce = elevation::fresh_nonce();
                        if let Err(err) = elevation::init_verify_file(&data_dir, &nonce) {
                            set_phase("failed", Some(err.to_string()));
                            return;
                        }
                        let outcome = elevation::launch_elevated_uac(&data_dir, &nonce, target);
                        let child = match outcome {
                            UacLaunchOutcome::Spawned(child) => child,
                            UacLaunchOutcome::Cancelled => {
                                elevation::cleanup_verify_file(&data_dir, &nonce);
                                set_phase("cancelled", None);
                                return;
                            }
                            UacLaunchOutcome::Failed(reason) => {
                                elevation::cleanup_verify_file(&data_dir, &nonce);
                                set_phase("failed", Some(reason));
                                return;
                            }
                        };
                        set_phase("verifying", None);
                        let wait_limit = if cfg!(windows) {
                            Duration::from_secs(12)
                        } else {
                            Duration::from_secs(60)
                        };
                        let deadline = Instant::now() + wait_limit;
                        let verified = loop {
                            if let Some(is_admin) =
                                elevation::read_verified_result(&data_dir, &nonce)
                            {
                                break if is_admin {
                                    Ok(())
                                } else {
                                    Err(Some(
                                        crate::i18n::engines::elevate_err_no_token().to_owned(),
                                    ))
                                };
                            }
                            match child.poll_state() {
                                ChildState::Running => {}
                                ChildState::Cancelled => break Err(None),
                                ChildState::Exited => {
                                    break Err(Some(
                                        crate::i18n::engines::elevate_err_exited().to_owned(),
                                    ))
                                }
                            }
                            if Instant::now() >= deadline {
                                break Err(Some(
                                    crate::i18n::engines::elevate_err_timeout().to_owned(),
                                ));
                            }
                            std::thread::sleep(Duration::from_millis(100));
                        };
                        match verified {
                            Ok(()) => {
                                set_phase("verified", None);
                                std::thread::sleep(Duration::from_millis(600));
                                #[cfg(feature = "desktop")]
                                if crate::tray::request_exit() {
                                    return;
                                }
                                if let Some(core) = core_weak.upgrade() {
                                    core.request_exit();
                                }
                            }
                            Err(None) => {
                                elevation::cleanup_verify_file(&data_dir, &nonce);
                                set_phase("cancelled", None);
                            }
                            Err(Some(reason)) => {
                                elevation::cleanup_verify_file(&data_dir, &nonce);
                                set_phase("failed", Some(reason));
                            }
                        }
                    })
                    .ok();
            }
            #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
            {
                let _ = (core, target);
                let mut state = page.elevation.lock();
                if state.generation == gen {
                    state.phase = "failed";
                    state.reason = Some("Elevation is not supported on this platform".into());
                }
            }
            value(gen)
        }),
        _ => return None,
    })
}

fn web_card(
    core: &std::sync::Arc<UnifiedCore>,
    method: &str,
    params: &Value,
    local: bool,
) -> Option<Result<Value>> {
    Some(match method {
        "save_web_settings" => {
            arg(params, 0).and_then(|wanted| value(core.save_web_settings(wanted)))
        }
        // A browser on another device also names the current password.
        "set_web_password" => (|| {
            let current: String = arg(params, 0)?;
            let new: String = arg(params, 1)?;
            value(core.set_web_password((!local).then_some(current), new))
        })(),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use proxyfilter_core::AppConfig;

    #[test]
    fn the_page_cannot_move_the_window() {
        assert_eq!(
            super::keep_geometry(
                "theme = \"light\"\nwindow_geometry = \"1,2,3,4\"\n",
                "theme = \"dark\"\nwindow_geometry = \"0,0,9,9\"\n"
            ),
            "theme = \"dark\"\nwindow_geometry = \"1,2,3,4\"\n"
        );
    }

    /// The page gets the profile as JSON and sends changed ones back that way.
    #[test]
    fn a_profile_survives_the_trip_to_the_page() {
        let config = AppConfig {
            default_rule_priority: Some(i32::MIN),
            ..AppConfig::default()
        };
        let sent = serde_json::to_string(&config).unwrap();
        let back: AppConfig = serde_json::from_str(&sent).unwrap();
        assert_eq!(serde_json::to_string(&back).unwrap(), sent);
    }

    /// The page draws one hop card per layer the server answers with.
    #[test]
    fn the_page_can_ask_about_hops_that_are_not_saved() {
        let dir = tempfile::tempdir().unwrap();
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap();
        let config = AppConfig {
            mixed_listen_addr: port.to_string(),
            ..AppConfig::default()
        };
        proxyfilter_core::PersistenceStore::new(dir.path())
            .save_config(&config)
            .unwrap();
        let core = crate::core::UnifiedCore::boot(dir.path().to_owned()).unwrap();
        let page = super::PageState::new(true);
        let ask = |method: &str, params: serde_json::Value| {
            super::answer(&core, &page, method, &params, true).unwrap()
        };
        let view = ask("draft_view", serde_json::json!([["a", "b"]]));
        assert_eq!(
            view["ok"]["layers"],
            serde_json::json!(["Untested", "Untested"])
        );
        // Both are answered, even in a restricted process.
        for method in ["trial_chain", "refresh_draft_exit"] {
            let answer = ask(method, serde_json::json!([["a"], null]));
            assert_ne!(answer["error"]["code"], "PF1113", "{method}");
        }
    }

    #[test]
    fn a_shared_data_folder_gets_nothing_that_runs_or_redirects() {
        let dir = tempfile::tempdir().unwrap();
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap();
        let config = AppConfig {
            mixed_listen_addr: port.to_string(),
            ..AppConfig::default()
        };
        proxyfilter_core::PersistenceStore::new(dir.path())
            .save_config(&config)
            .unwrap();
        let core = crate::core::UnifiedCore::boot(dir.path().to_owned()).unwrap();
        let page = super::PageState::new(true);
        let ask = |method: &str| {
            super::answer(&core, &page, method, &serde_json::json!([]), true).unwrap()
        };
        for method in [
            "scripts_save",
            "scripts_run",
            "start_install",
            "install_progress",
            "download_release",
            "kept_release",
            "install_release",
            "set_boot_start",
            "save_web_settings",
            "set_web_password",
            "open_folder",
            "reveal_file",
            "list_folder",
            "scan_programs",
            "inspect_program",
            "program_icon",
            "wifi.connect",
            "quit",
        ] {
            assert_eq!(ask(method)["error"]["code"], "PF1113", "{method}");
        }
        assert!(ask("list_profiles")["ok"].is_array());

        let call = |params: serde_json::Value| {
            super::answer(&core, &page, "mirror", &params, true).unwrap()
        };
        let first = call(serde_json::json!([u64::MAX]));
        let logs = &first["ok"]["logs"];
        assert!(logs.is_object(), "initial mirror must include logs");
        let version = serde_json::json!([
            logs["total_recorded"],
            logs["auto_clear_count"],
            logs["used_bytes"]
        ]);
        let same = call(serde_json::json!([first["ok"]["revision"], version]));
        assert!(
            same["ok"]["logs"].is_null(),
            "unchanged logs must be omitted"
        );
        core.telemetry.mem_logs().push(
            proxyfilter_core::MemLogLevel::Info,
            proxyfilter_core::MemLogCategory::Engine,
            "mirror-test",
            "new entry",
        );
        let changed = call(serde_json::json!([first["ok"]["revision"], version]));
        assert!(
            changed["ok"]["logs"].is_object(),
            "new log must resend snapshot"
        );

        // Incremental mirror options: startup bundle, zero connections, and log deltas.
        let boot_raw = super::answer_json(
            &core,
            &page,
            "mirror",
            &serde_json::json!([
                u64::MAX,
                null,
                { "connections": 0, "want_host": true, "want_startup": true }
            ]),
            true,
        )
        .unwrap();
        let boot: serde_json::Value = serde_json::from_str(&boot_raw).unwrap();
        assert!(boot["ok"]["startup"]["engines"].is_array());
        assert!(boot["ok"]["startup"]["host_compat"]["readiness"].is_array());
        assert_eq!(
            boot["ok"]["telemetry"]["recent_connections"]
                .as_array()
                .unwrap()
                .len(),
            0
        );
        let init_logs = &boot["ok"]["logs"];
        let clears = init_logs["auto_clear_count"].as_u64().unwrap();
        let used = init_logs["used_bytes"].as_u64().unwrap();
        let last_seq = init_logs["entries"][0]["seq"].as_u64().unwrap();
        let quiet: serde_json::Value = serde_json::from_str(
            &super::answer_json(
                &core,
                &page,
                "mirror",
                &serde_json::json!([
                    boot["ok"]["revision"],
                    null,
                    { "connections": 0, "logs_since": [last_seq, clears, used], "want_host": false }
                ]),
                true,
            )
            .unwrap(),
        )
        .unwrap();
        assert!(quiet["ok"]["host"].is_null());
        assert!(quiet["ok"]["logs"].is_null());
        assert!(quiet["ok"]["log_delta"].is_null());

        core.telemetry.mem_logs().push(
            proxyfilter_core::MemLogLevel::Info,
            proxyfilter_core::MemLogCategory::Engine,
            "delta-test",
            "appended",
        );
        let delta: serde_json::Value = serde_json::from_str(
            &super::answer_json(
                &core,
                &page,
                "mirror",
                &serde_json::json!([
                    boot["ok"]["revision"],
                    null,
                    { "connections": 0, "logs_since": [last_seq, clears, used], "want_host": false }
                ]),
                true,
            )
            .unwrap(),
        )
        .unwrap();
        assert!(delta["ok"]["logs"].is_null());
        assert_eq!(
            delta["ok"]["log_delta"]["entries"][0]["target"],
            "delta-test"
        );

        let compat: serde_json::Value = serde_json::from_str(
            &super::answer_json(&core, &page, "host_compat", &serde_json::json!(null), true)
                .unwrap(),
        )
        .unwrap();
        assert!(compat["ok"]["readiness"].is_array());
        assert!(compat["ok"]["elevated_readiness"].is_array());

        #[cfg(unix)]
        {
            let secret = dir.path().join("secret");
            std::fs::write(&secret, "root only").unwrap();
            let link = dir.path().join("ui_prefs.toml");
            std::os::unix::fs::symlink(&secret, &link).unwrap();
            let call = |method: &str, params: serde_json::Value| {
                super::answer(&core, &page, method, &params, true).unwrap()
            };
            let read = call("read_ui_file", serde_json::json!(["ui_prefs.toml"]));
            assert!(read["error"].is_object(), "{read}");
            call(
                "write_ui_file",
                serde_json::json!(["ui_prefs.toml", "theme = 1"]),
            );
            assert_eq!(std::fs::read_to_string(&secret).unwrap(), "root only");
            assert!(!std::fs::symlink_metadata(&link).unwrap().is_symlink());
        }
        core.shutdown().unwrap();
    }
}
