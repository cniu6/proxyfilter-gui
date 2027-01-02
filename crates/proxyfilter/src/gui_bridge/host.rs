//! Core + Tray host process on Windows, Linux, and macOS.
//!
//! Owns `UnifiedCore`, `WifiController`, `TrayHandle`, the private owner-only
//! UI bridge server, and the GUI child watchdog. A hang, crash, or GPU reset in
//! the GPUI window child never affects packet forwarding or the tray icon.
use super::protocol::{
    endpoint_name, random_token, tokens_match, BootstrapPayload, BridgeRequest, ControlWaitReply,
    GuiExitIntent, GuiFault, GuiHeartbeat, HostToGuiCmd, UnlockBootstrap, UnlockReply,
    UnlockRequest,
};
use super::supervisor::{ChildExitAction, SupervisorState, QUIT_GRACE, SHOW_ACK_TIMEOUT};
use super::transport::{
    allow_foreground, configure_parent_death, is_hwnd_hung, BridgeServer, GuiJob,
};
use super::{UI_CLIENT_FLAG, UI_UNLOCK_FLAG};
use crate::core::{notices, wifi::WifiController, UnifiedCore};
use crate::elevation::ElevationTarget;
use crate::i18n::{self, shell as shell_tr};
use crate::problem::Problem;
use crate::tray::{TrayEvent, TrayHandle, TrayLabels, TrayStatus};
use crate::web::api::{answer_json, PageState};
use anyhow::Result;
use parking_lot::{Condvar, Mutex};
use proxyfilter_engine::EngineStatus;
use serde_json::{json, Value};
use std::io::Write;
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

#[cfg(target_os = "macos")]
const LOOP_TICK: Duration = Duration::from_millis(100);
#[cfg(not(target_os = "macos"))]
const LOOP_TICK: Duration = Duration::from_millis(200);
const STATUS_TICK: Duration = Duration::from_secs(1);

#[cfg(target_os = "macos")]
struct MacHostApp {
    app: objc2::rc::Retained<objc2_app_kit::NSApplication>,
}

#[cfg(target_os = "macos")]
impl MacHostApp {
    fn init() -> Option<Self> {
        use objc2::MainThreadMarker;
        use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy};
        let mtm = MainThreadMarker::new()?;
        let app = NSApplication::sharedApplication(mtm);
        let _ = app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
        app.finishLaunching();
        Some(Self { app })
    }

    fn pump(&self, max_wait: Duration) {
        use objc2_app_kit::NSEventMask;
        use objc2_foundation::{NSDate, NSDefaultRunLoopMode};
        objc2::rc::autoreleasepool(|_| {
            // SAFETY: `NSDefaultRunLoopMode` is an immutable Foundation constant.
            let mode = unsafe { NSDefaultRunLoopMode };
            let deadline = NSDate::dateWithTimeIntervalSinceNow(max_wait.as_secs_f64());
            let Some(first) = self.app.nextEventMatchingMask_untilDate_inMode_dequeue(
                NSEventMask::Any,
                Some(&deadline),
                mode,
                true,
            ) else {
                return;
            };
            self.app.sendEvent(&first);
            let past = NSDate::distantPast();
            for _ in 0..64 {
                let Some(next) = self.app.nextEventMatchingMask_untilDate_inMode_dequeue(
                    NSEventMask::Any,
                    Some(&past),
                    mode,
                    true,
                ) else {
                    break;
                };
                self.app.sendEvent(&next);
            }
        });
    }
}

struct SharedControl {
    token: String,
    supervisor: SupervisorState,
    pending_cmd: Option<HostToGuiCmd>,
    next_seq: u64,
    acked_seq: u64,
    visual_tray: bool,
    recovered_fault: Option<GuiFault>,
    /// Incremented whenever Host spawns a new child so late RPCs from an old
    /// child never mutate the new child's state.
    generation: u64,
}

struct HostControl {
    state: Mutex<SharedControl>,
    wake: Condvar,
}

impl HostControl {
    fn new(token: String, visual_tray: bool) -> Self {
        Self {
            state: Mutex::new(SharedControl {
                token,
                supervisor: SupervisorState::default(),
                pending_cmd: None,
                next_seq: 1,
                acked_seq: 0,
                visual_tray,
                recovered_fault: None,
                generation: 0,
            }),
            wake: Condvar::new(),
        }
    }

    fn set_visual_tray(&self, visual: bool) {
        self.state.lock().visual_tray = visual;
    }

    fn push_cmd(&self, make: impl FnOnce(u64) -> HostToGuiCmd) -> u64 {
        let mut st = self.state.lock();
        let seq = st.next_seq;
        st.next_seq = st.next_seq.wrapping_add(1).max(1);
        st.pending_cmd = Some(make(seq));
        self.wake.notify_all();
        seq
    }

    fn wait_for_ack(&self, seq: u64, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        let mut st = self.state.lock();
        while st.acked_seq < seq {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() || self.wake.wait_for(&mut st, left).timed_out() {
                return st.acked_seq >= seq;
            }
        }
        true
    }

    fn handle_control_wait(&self, params: &Value) -> Value {
        let hb: GuiHeartbeat = serde_json::from_value(params.clone()).unwrap_or_default();
        let hwnd_hung = is_hwnd_hung(hb.hwnd);
        let mut st = self.state.lock();
        st.supervisor.on_heartbeat(Instant::now(), hb, hwnd_hung);
        if st.pending_cmd.is_none() {
            let _ = self.wake.wait_for(&mut st, Duration::from_millis(500));
        }
        let reply = ControlWaitReply {
            cmd: st.pending_cmd.take(),
            visual_tray: st.visual_tray,
            locale_tag: i18n::current().tag().to_owned(),
        };
        serde_json::to_value(reply).unwrap_or(Value::Null)
    }

    fn handle_ack(&self, seq: u64) {
        let mut st = self.state.lock();
        if seq > st.acked_seq {
            st.acked_seq = seq;
            self.wake.notify_all();
        }
    }

    fn handle_intent(&self, intent: GuiExitIntent) {
        self.state.lock().supervisor.set_exit_intent(intent);
    }

    fn begin_spawn(&self) -> (String, bool, Option<GuiFault>) {
        let mut st = self.state.lock();
        st.generation = st.generation.wrapping_add(1);
        st.pending_cmd = None;
        st.supervisor.on_spawned(Instant::now());
        (st.token.clone(), st.visual_tray, st.recovered_fault.take())
    }

    fn set_recovered_fault(&self, fault: GuiFault) {
        self.state.lock().recovered_fault = Some(fault);
    }

    fn finish_exit(&self, has_visual_tray: bool) -> ChildExitAction {
        self.state
            .lock()
            .supervisor
            .on_child_exited(Instant::now(), has_visual_tray)
    }

    fn check_hang(&self) -> bool {
        self.state
            .lock()
            .supervisor
            .check_hang_transition(Instant::now())
    }

    fn is_hung(&self) -> bool {
        let st = self.state.lock();
        st.supervisor.is_hung(Instant::now()) || is_hwnd_hung(st.supervisor.last_hwnd())
    }

    fn last_hidden(&self) -> bool {
        self.state.lock().supervisor.is_hidden()
    }

    fn is_starting(&self) -> bool {
        self.state.lock().supervisor.is_starting(Instant::now())
    }
}

struct GuiChild {
    child: Child,
    // Kept open for the lifetime of the child; closing it signals parent death.
    _stdin: ChildStdin,
}

impl GuiChild {
    fn pid(&self) -> u32 {
        self.child.id()
    }

    fn try_wait(&mut self) -> Option<std::process::ExitStatus> {
        self.child.try_wait().ok().flatten()
    }

    fn kill_and_reap(mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn host_tray_labels() -> TrayLabels {
    TrayLabels {
        tip: "ProxyFilterGUI",
        open: shell_tr::tray_open(),
        hide: shell_tr::tray_hide(),
        restart_gui: shell_tr::tray_restart_gui(),
        exit: shell_tr::tray_exit(),
    }
}

fn tray_status_for(status: EngineStatus) -> TrayStatus {
    match status {
        EngineStatus::Running => TrayStatus::Running,
        EngineStatus::Degraded => TrayStatus::Degraded,
        EngineStatus::StubReady | EngineStatus::Stopped => TrayStatus::Idle,
    }
}

fn spawn_gui_child(
    job: Option<&GuiJob>,
    endpoint: &str,
    control: &HostControl,
    data_dir: &Path,
    auto_activate: Option<ElevationTarget>,
    activation_token: Option<&str>,
) -> Result<GuiChild> {
    let exe = std::env::current_exe()?;
    let mut cmd = Command::new(exe);
    cmd.arg(UI_CLIENT_FLAG)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let activation_token = activation_token.filter(|t| !t.is_empty());
    #[cfg(target_os = "linux")]
    if let Some(token) = activation_token {
        cmd.env("XDG_ACTIVATION_TOKEN", token);
    } else {
        cmd.env_remove("XDG_ACTIVATION_TOKEN");
        cmd.env_remove("DESKTOP_STARTUP_ID");
    }
    configure_parent_death(&mut cmd);
    let mut child = cmd.spawn()?;
    if let Some(job) = job {
        if let Err(err) = job.assign(&child) {
            tracing::warn!(%err, "failed to assign GUI child to job object");
        }
    }
    let Some(mut stdin) = child.stdin.take() else {
        let _ = child.kill();
        let _ = child.wait();
        anyhow::bail!("missing stdin pipe for GUI child");
    };
    let (token, visual_tray, recovered_fault) = control.begin_spawn();
    let payload = BootstrapPayload {
        endpoint: endpoint.to_owned(),
        token,
        data_dir: data_dir.to_path_buf(),
        auto_activate: auto_activate.map(|t| t.as_token().to_owned()),
        host_pid: std::process::id(),
        visual_tray,
        recovered_fault,
        activation_token: activation_token.map(str::to_owned),
    };
    let mut line = serde_json::to_vec(&payload)?;
    line.push(b'\n');
    stdin.write_all(&line)?;
    stdin.flush()?;
    Ok(GuiChild {
        child,
        _stdin: stdin,
    })
}

fn stop_child(child: Option<GuiChild>, control: &HostControl, grace: Duration) {
    let Some(mut child) = child else { return };
    let _seq = control.push_cmd(|seq| HostToGuiCmd::Quit { seq });
    let deadline = Instant::now() + grace;
    while Instant::now() < deadline {
        if child.try_wait().is_some() {
            return;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    child.kill_and_reap();
}

fn err_frame(code: &str, text: &str) -> Vec<u8> {
    serde_json::to_vec(&json!({ "error": { "code": code, "text": text } })).unwrap_or_default()
}

fn ok_frame(value: Value) -> Vec<u8> {
    serde_json::to_vec(&json!({ "ok": value })).unwrap_or_default()
}

/// Handle a tray-initiated crash/hang recovery notification.
fn report_gui_fault(
    core: &UnifiedCore,
    tray: Option<&TrayHandle>,
    control: &HostControl,
    fault: GuiFault,
) {
    control.set_recovered_fault(fault);
    match fault {
        GuiFault::Crashed => {
            core.journal().report(notices::GUI_CRASHED);
            if let Some(tray) = tray {
                tray.set_tip(None);
                tray.notify_balloon(
                    shell_tr::tray_gui_crashed_title(),
                    shell_tr::tray_gui_crashed_body(),
                );
            }
        }
        GuiFault::Hung => {
            core.journal().report(notices::GUI_HUNG);
            if let Some(tray) = tray {
                tray.set_tip(Some(shell_tr::tray_gui_hung_tip()));
                tray.notify_balloon(
                    shell_tr::tray_gui_hung_title(),
                    shell_tr::tray_gui_hung_body(),
                );
            }
        }
    }
}

/// Run the long-lived Core + Tray host process on Windows, Linux, and macOS.
pub(crate) fn run_host(
    core: Arc<UnifiedCore>,
    minimized: bool,
    auto_activate: Option<ElevationTarget>,
) -> Result<()> {
    #[cfg(unix)]
    core.stop_on_signal();
    #[cfg(windows)]
    core.stop_on_session_end();

    // Activate persisted language before creating the tray so menu labels match immediately.
    i18n::activate(core.preferences().language);
    let mut last_locale = i18n::current();

    // Initialize NSApplication with Accessory policy before creating NSStatusItem
    // so the Host lives strictly in the menu bar without a duplicate Dock icon.
    #[cfg(target_os = "macos")]
    let mac_app = MacHostApp::init();

    let (tray_tx, tray_rx) = mpsc::channel();
    crate::tray::register_show_signal(tray_tx.clone());
    let tray = crate::tray::tray_supported().then(|| {
        TrayHandle::spawn(
            host_tray_labels(),
            crate::tray::instance_tag(&core.data_dir),
            tray_tx,
        )
    });
    let tray = tray.flatten();
    let has_visual_tray = || tray.as_ref().is_some_and(TrayHandle::visual);

    let wifi = WifiController::new(&core.data_dir, Arc::clone(&core.loop_guard));
    let page = Arc::new(PageState::with_wifi(false, Some(wifi.clone())));

    let token = random_token();
    let control = Arc::new(HostControl::new(token.clone(), has_visual_tray()));
    let endpoint = endpoint_name(&core.data_dir, "ui");
    let server = {
        let core_ref = Arc::clone(&core);
        let page_ref = Arc::clone(&page);
        let control_ref = Arc::clone(&control);
        BridgeServer::bind(
            &endpoint,
            Arc::new(move |raw| {
                let Ok(req) = serde_json::from_slice::<BridgeRequest>(raw) else {
                    return err_frame("PF5203", "bad frame");
                };
                if !tokens_match(&token, &req.token) {
                    return err_frame("PF5205", "unauthorized");
                }
                match req.method.as_str() {
                    "__control_wait" => ok_frame(control_ref.handle_control_wait(&req.params)),
                    "__control_ack" => {
                        let seq = req.params.get(0).and_then(Value::as_u64).unwrap_or(0);
                        control_ref.handle_ack(seq);
                        ok_frame(Value::Null)
                    }
                    "__gui_intent" => {
                        if let Some(first) = req.params.as_array().and_then(|a| a.first()) {
                            if let Ok(intent) =
                                serde_json::from_value::<GuiExitIntent>(first.clone())
                            {
                                control_ref.handle_intent(intent);
                            }
                        }
                        ok_frame(Value::Null)
                    }
                    "__host_info" => {
                        let st = control_ref.state.lock();
                        ok_frame(json!({
                            "visual_tray": st.visual_tray,
                            "recovered_fault": st.recovered_fault,
                        }))
                    }
                    method => answer_json(&core_ref, &page_ref, method, &req.params, true)
                        .map(String::into_bytes)
                        .unwrap_or_else(|| err_frame("PF5211", "unknown method")),
                }
            }),
        )?
    };
    let endpoint = server.name();
    let job = match GuiJob::new() {
        Ok(job) => Some(job),
        Err(err) => {
            tracing::warn!(%err, "could not create GUI job object; relying on stdin EOF watcher");
            None
        }
    };

    if let Some(tray) = &tray {
        tray.update_status(tray_status_for(core.display_status()));
    }
    let mut pending_auto_activate = auto_activate;
    let mut child: Option<GuiChild> = None;
    let mut last_status = core.display_status();
    let mut last_tick = Instant::now();

    let initial_visual = if minimized {
        tray.as_ref()
            .is_some_and(|t| t.wait_initial_visual(Duration::from_millis(600)))
    } else {
        has_visual_tray()
    };
    control.set_visual_tray(initial_visual);

    #[cfg(target_os = "linux")]
    let mut initial_activation_token = std::env::var("XDG_ACTIVATION_TOKEN")
        .ok()
        .filter(|t| !t.is_empty());
    #[cfg(not(target_os = "linux"))]
    let mut initial_activation_token: Option<String> = None;

    if minimized && initial_visual {
        crate::core::startup_scripts::spawn_boot_scripts(core.data_dir.clone(), false);
    } else {
        match spawn_gui_child(
            job.as_ref(),
            &endpoint,
            &control,
            &core.data_dir,
            pending_auto_activate.take(),
            initial_activation_token.take().as_deref(),
        ) {
            Ok(spawned) => child = Some(spawned),
            Err(err) => tracing::warn!(%err, "failed to launch initial GUI child"),
        }
        if minimized {
            crate::core::startup_scripts::spawn_boot_scripts(core.data_dir.clone(), false);
        }
    }

    loop {
        if core.exit_requested() {
            break;
        }
        let visual = has_visual_tray();
        control.set_visual_tray(visual);

        // Drain tray events on the core host loop — never blocked by GPUI.
        let mut should_exit = false;
        while let Ok(event) = tray_rx.try_recv() {
            match event {
                TrayEvent::Show(act_token) => {
                    if let Some(tray) = &tray {
                        tray.set_tip(None);
                    }
                    if let Some(running) = child.as_mut() {
                        if running.try_wait().is_some() {
                            child = None;
                            let _ = control.finish_exit(visual);
                        }
                    }
                    if let Some(existing) = child.as_ref() {
                        allow_foreground(existing.pid());
                        let hung = control.is_hung();
                        let starting = control.is_starting();
                        let seq = if !hung {
                            Some(control.push_cmd(|seq| HostToGuiCmd::Show {
                                seq,
                                token: act_token.clone(),
                            }))
                        } else {
                            None
                        };
                        let ok = seq.is_some_and(|s| control.wait_for_ack(s, SHOW_ACK_TIMEOUT));
                        if !ok && !starting {
                            if let Some(stuck) = child.take() {
                                stuck.kill_and_reap();
                            }
                            let _ = control.finish_exit(visual);
                            report_gui_fault(&core, tray.as_ref(), &control, GuiFault::Hung);
                        }
                    }
                    if child.is_none() {
                        if let Ok(spawned) = spawn_gui_child(
                            job.as_ref(),
                            &endpoint,
                            &control,
                            &core.data_dir,
                            None,
                            act_token.as_deref(),
                        ) {
                            allow_foreground(spawned.pid());
                            child = Some(spawned);
                        }
                    }
                }
                TrayEvent::Hide => {
                    if let Some(existing) = child.as_ref() {
                        if control.is_hung() {
                            if let Some(stuck) = child.take() {
                                stuck.kill_and_reap();
                            }
                            let _ = control.finish_exit(visual);
                            report_gui_fault(&core, tray.as_ref(), &control, GuiFault::Hung);
                        } else {
                            let _ = existing.pid();
                            control.push_cmd(|seq| HostToGuiCmd::Hide { seq });
                        }
                    }
                }
                TrayEvent::RestartGui => {
                    if let Some(tray) = &tray {
                        tray.set_tip(None);
                    }
                    stop_child(child.take(), &control, Duration::from_millis(500));
                    let _ = control.finish_exit(visual);
                    if let Ok(spawned) = spawn_gui_child(
                        job.as_ref(),
                        &endpoint,
                        &control,
                        &core.data_dir,
                        None,
                        None,
                    ) {
                        allow_foreground(spawned.pid());
                        child = Some(spawned);
                    }
                }
                TrayEvent::Exit => {
                    should_exit = true;
                    break;
                }
            }
        }
        if should_exit {
            break;
        }

        // Observe GUI child exit and apply supervisor recovery policy.
        if let Some(running) = child.as_mut() {
            if running.try_wait().is_some() {
                child = None;
                match control.finish_exit(visual) {
                    ChildExitAction::StayInTray => {
                        if let Some(tray) = &tray {
                            tray.set_tip(None);
                        }
                    }
                    ChildExitAction::ShutdownHost => break,
                    ChildExitAction::NotifyCrashAndStay => {
                        report_gui_fault(&core, tray.as_ref(), &control, GuiFault::Crashed);
                    }
                    ChildExitAction::Relaunch => {
                        core.journal().report(notices::GUI_CRASHED);
                        control.set_recovered_fault(GuiFault::Crashed);
                        match spawn_gui_child(
                            job.as_ref(),
                            &endpoint,
                            &control,
                            &core.data_dir,
                            None,
                            None,
                        ) {
                            Ok(spawned) => child = Some(spawned),
                            Err(_) => break,
                        }
                    }
                }
            } else if !control.last_hidden() && control.check_hang() {
                report_gui_fault(&core, tray.as_ref(), &control, GuiFault::Hung);
            }
        }

        // Periodic host work: Wi-Fi automation, tray badge status & language sync.
        if last_tick.elapsed() >= STATUS_TICK {
            last_tick = Instant::now();
            wifi.tick();
            let status = core.display_status();
            if status != last_status {
                last_status = status;
                if let Some(tray) = &tray {
                    tray.update_status(tray_status_for(status));
                }
            }
            let current_locale = i18n::current();
            if current_locale != last_locale {
                last_locale = current_locale;
                if let Some(tray) = &tray {
                    tray.update_labels(host_tray_labels());
                }
            }
            #[cfg(target_os = "macos")]
            if let Some(tray) = &tray {
                tray.repaint();
            }
        }

        #[cfg(target_os = "macos")]
        if let Some(app) = &mac_app {
            app.pump(LOOP_TICK);
        } else {
            std::thread::sleep(LOOP_TICK);
        }
        #[cfg(not(target_os = "macos"))]
        std::thread::sleep(LOOP_TICK);
    }

    stop_child(child.take(), &control, QUIT_GRACE);
    drop(job);
    drop(tray);
    drop(server);
    core.shutdown()
}

/// Host-side unlock gate for encrypted profiles: spawns `--ui-unlock`, verifies
/// the passphrase locally over a one-shot owner-only pipe, then transitions
/// directly into [`run_host`] without keeping any passphrase in memory.
pub(crate) fn run_unlock_host(
    data_dir: std::path::PathBuf,
    minimized: bool,
    auto_activate: Option<ElevationTarget>,
) -> Result<()> {
    if let Ok((lang_prefs, _)) =
        proxyfilter_core::PersistenceStore::new(&data_dir).load_preferences_with_warning()
    {
        i18n::activate(lang_prefs.language);
    }
    let token = random_token();
    let unlocked: Arc<Mutex<Option<Arc<UnifiedCore>>>> = Arc::new(Mutex::new(None));
    let endpoint = endpoint_name(&data_dir, "unlock");
    let server = {
        let dir = data_dir.clone();
        let token = token.clone();
        let unlocked = Arc::clone(&unlocked);
        BridgeServer::bind(
            &endpoint,
            Arc::new(move |raw| {
                let Ok(req) = serde_json::from_slice::<UnlockRequest>(raw) else {
                    return serde_json::to_vec(&UnlockReply {
                        ok: false,
                        code: Some("PF5203".into()),
                        text: Some(String::new()),
                    })
                    .unwrap_or_default();
                };
                if !tokens_match(&token, &req.token) {
                    return serde_json::to_vec(&UnlockReply {
                        ok: false,
                        code: Some("PF5205".into()),
                        text: Some(String::new()),
                    })
                    .unwrap_or_default();
                }
                let pw = zeroize::Zeroizing::new(req.passphrase);
                let result =
                    UnifiedCore::boot_desktop_with_passphrase(dir.clone(), Some(pw.as_str()));
                drop(pw);
                let reply = match result {
                    Ok(core) => {
                        *unlocked.lock() = Some(core);
                        UnlockReply {
                            ok: true,
                            code: None,
                            text: None,
                        }
                    }
                    Err(err) => {
                        let problem = Problem::from_error(&err);
                        UnlockReply {
                            ok: false,
                            code: Some(problem.code().to_owned()),
                            text: Some(problem.text().to_owned()),
                        }
                    }
                };
                serde_json::to_vec(&reply).unwrap_or_default()
            }),
        )?
    };
    let endpoint = server.name();
    let job = GuiJob::new().ok();
    let exe = std::env::current_exe()?;
    let mut cmd = Command::new(exe);
    cmd.arg(UI_UNLOCK_FLAG)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    configure_parent_death(&mut cmd);
    let mut child = cmd.spawn()?;
    if let Some(job) = &job {
        let _ = job.assign(&child);
    }
    if let Some(mut stdin) = child.stdin.take() {
        let bootstrap = UnlockBootstrap {
            endpoint,
            token,
            data_dir: data_dir.to_path_buf(),
            host_pid: std::process::id(),
        };
        if let Ok(mut line) = serde_json::to_vec(&bootstrap) {
            line.push(b'\n');
            let _ = stdin.write_all(&line);
            let _ = stdin.flush();
        }
        let _ = child.wait();
    } else {
        let _ = child.kill();
        let _ = child.wait();
    }
    drop(server);
    drop(job);
    let Some(core) = unlocked.lock().take() else {
        return Ok(());
    };
    run_host(core, minimized, auto_activate)
}
