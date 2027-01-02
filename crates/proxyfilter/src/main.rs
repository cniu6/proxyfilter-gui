// Without the window, what only the window reads goes unused.
#![cfg_attr(all(feature = "console", not(feature = "desktop")), allow(dead_code))]
#![cfg_attr(
    all(
        windows,
        any(feature = "desktop", feature = "web-shell"),
        not(debug_assertions)
    ),
    windows_subsystem = "windows"
)]

pub mod core;
mod elevation;
#[cfg(feature = "desktop")]
mod format;
#[cfg(feature = "desktop")]
mod gui_bridge;
mod i18n;
mod ipc;
mod journal;
mod problem;
#[cfg(windows)]
mod quit;
mod service;
#[cfg(feature = "web-shell")]
mod shell;
#[cfg(any(feature = "desktop", feature = "web-shell"))]
mod system;
#[cfg(any(feature = "desktop", all(windows, feature = "web-shell")))]
mod tray;
#[cfg(feature = "desktop")]
mod ui;
mod web;

use crate::core::{cli, UnifiedCore};
use crate::problem::Problem;
use anyhow::Result;
use std::process::ExitCode;

/// Human-readable version shared by the GUI, CLI, diagnostics and update requests.
pub(crate) const VERSION: &str = env!("PF_DISPLAY_VERSION");

/// The folder, beside the program, of the browser that the Windows 7 installer
/// with a browser inside puts there.
#[cfg(windows)]
pub(crate) const BROWSER_FOLDER: &str = "browser";

#[cfg(windows)]
pub(crate) fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

fn main() -> ExitCode {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    // Before anything opens: the installer runs this against a live copy.
    #[cfg(windows)]
    if let Some(code) = quit::run_command(&args) {
        return code;
    }
    #[cfg(feature = "desktop")]
    if let Some(result) = gui_bridge::run_hidden_command(&args) {
        return match result {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                let problem = Problem::from_error(&error);
                eprintln!("{problem} · {}", problem.code());
                ExitCode::from(ipc::exit_status(problem.code()))
            }
        };
    }
    #[cfg(all(
        windows,
        any(feature = "desktop", feature = "web-shell"),
        not(debug_assertions)
    ))]
    if cli::is_console_invocation(&args) {
        // GUI releases normally have no console. Piped and detached invocations can
        // legitimately lack one, so this is not a prerequisite to running CLI commands.
        let _ = proxyfilter_engine::platform::attach_parent_console();
    }
    match run(args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            if let Some(json_err) = error.downcast_ref::<crate::core::cli_cmd::JsonExit>() {
                return ExitCode::from(json_err.0);
            }
            // The default Result termination handler would print the entire cause chain.
            let problem = Problem::from_error(&error);
            eprintln!("{problem} · {}", problem.code());
            ExitCode::from(ipc::exit_status(problem.code()))
        }
    }
}

/// How the Windows uninstaller takes out the NDIS driver this program
/// installed. A driver that was there before is left alone.
const REMOVE_NDIS_FLAG: &str = "--remove-ndis-driver";

fn run(args: Vec<std::ffi::OsString>) -> Result<()> {
    if let Some(result) = crate::core::strict_mode::run_command(&args) {
        return result;
    }
    if let Some(result) = service::run_admin_command(&args) {
        return result;
    }
    if let [only] = args.as_slice() {
        if only == REMOVE_NDIS_FLAG {
            // The exit status says whether it worked; nothing is printed.
            return proxyfilter_engine::remove_bundled_driver().map(drop);
        }
    }
    if let Some(done) = crate::core::exit_guard::run_hidden_command(&args) {
        // Cleanup runs of this executable print nothing and open no window.
        if done {
            return Ok(());
        }
        return Err(Problem::new(crate::i18n::cli::unknown_option, "PF4009").into());
    }
    // Read only an explicitly named data directory before parsing, so help and
    // malformed arguments never open or lock the user's real profile.
    i18n::activate(cli::explicit_language(&args).unwrap_or(proxyfilter_core::Language::System));
    // Each relayed connection holds two sockets; the default soft limit
    // (256 for macOS GUI apps, often 1024 on Linux) runs out first.
    let _ = proxyfilter_engine::limits::raise_open_file_limit();
    let is_subcommand = cli::is_subcommand_invocation(&args);
    let options = match cli::Options::parse(args) {
        Ok(cli::Invocation::Version) => {
            println!("ProxyFilterGUI {VERSION}");
            return Ok(());
        }
        Ok(cli::Invocation::Help) => {
            println!("{}", i18n::cli::help());
            return Ok(());
        }
        Ok(cli::Invocation::Command(mut cmd)) => {
            if !cmd.data_dir_given {
                cmd.data_dir = cli::existing_data_dir();
            }
            if let Err(error) = crate::core::cli_cmd::execute(cmd) {
                return Err(crate::core::cli_cmd::json_exit(&error));
            }
            return Ok(());
        }
        Ok(cli::Invocation::Run(options)) => options,
        Err(error) if is_subcommand => return Err(crate::core::cli_cmd::json_exit(&error)),
        Err(error) => return Err(error),
    };
    let mut options = options;
    if options.ipc_status {
        // Read-only: no directory move, lock, journal or profile is opened.
        return ipc::print_status(&options.data_dir);
    }
    options.settle_data_dir();
    #[cfg(feature = "desktop")]
    if let Some(previous) = options.after_update {
        crate::core::update::wait_for_exit(previous);
    }
    if options.service {
        // Defer encrypted-profile passphrase resolution until after SCM connects
        // via StartServiceCtrlDispatcherW so Windows receives a specific PF1048 stop
        // state instead of generic Error 1053.
        return crate::service::run_dispatcher(options.data_dir, None);
    }
    if let Some(nonce) = options.elevated_verify.as_deref() {
        let is_admin = proxyfilter_engine::probe_host(Some(&options.data_dir)).is_elevated;
        let _ = crate::elevation::write_verified_result(&options.data_dir, nonce, is_admin);
        if !is_admin {
            #[cfg(feature = "desktop")]
            return Err(Problem::new(crate::i18n::engines::elevate_err_no_token, "PF4009").into());
            #[cfg(not(feature = "desktop"))]
            return Err(Problem::new(crate::i18n::cli::unknown_option, "PF4009").into());
        }
        let locked = proxyfilter_core::PersistenceStore::new(&options.data_dir)
            .is_encrypted()
            .unwrap_or(false)
            && crate::core::passphrase::env_passphrase_file().is_none();
        // Wait for the standard-user window to observe verification and release the data_dir lock.
        let mut waited_boot: Option<Result<std::sync::Arc<UnifiedCore>>> = None;
        if !locked {
            for _ in 0..80 {
                match UnifiedCore::boot_desktop(options.data_dir.clone()) {
                    Ok(core) => {
                        waited_boot = Some(Ok(core));
                        break;
                    }
                    Err(error) if Problem::from_error(&error).code() == "PF1001" => {
                        std::thread::sleep(std::time::Duration::from_millis(100));
                    }
                    Err(error) => {
                        waited_boot = Some(Err(error));
                        break;
                    }
                }
            }
        }
        crate::elevation::cleanup_verify_file(&options.data_dir, nonce);
        #[cfg(feature = "desktop")]
        {
            if locked {
                if let Ok(report) =
                    ipc::status(&options.data_dir, std::time::Duration::from_millis(500))
                {
                    return desktop_remote(options.data_dir, report, options.minimized);
                }
                #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
                return gui_bridge::run_unlock_host(
                    options.data_dir,
                    options.minimized,
                    options.auto_activate,
                );
                #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
                return desktop_unlock(options.data_dir, options.minimized, options.auto_activate);
            }
            let data_dir = options.data_dir.clone();
            let boot =
                waited_boot.unwrap_or_else(|| UnifiedCore::boot_desktop(options.data_dir.clone()));
            match boot {
                Ok(core) => {
                    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
                    gui_bridge::run_host(core, options.minimized, options.auto_activate)?;
                    #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
                    {
                        desktop(
                            Ok(gui_bridge::client::UiCore::local(std::sync::Arc::clone(
                                &core,
                            ))),
                            options.minimized,
                            options.auto_activate,
                            None,
                        )?;
                        core.shutdown()?;
                    }
                }
                Err(error)
                    if Problem::from_error(&error).code() == "PF1040"
                        && crate::core::passphrase::env_passphrase_file().is_none() =>
                {
                    if let Ok(report) =
                        ipc::status(&data_dir, std::time::Duration::from_millis(500))
                    {
                        return desktop_remote(data_dir, report, options.minimized);
                    }
                    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
                    return gui_bridge::run_unlock_host(
                        data_dir,
                        options.minimized,
                        options.auto_activate,
                    );
                    #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
                    return desktop_unlock(data_dir, options.minimized, options.auto_activate);
                }
                Err(error) => {
                    let detail = error
                        .chain()
                        .find_map(|e| e.downcast_ref::<proxyfilter_core::issue::ConfigDiagnostic>())
                        .map(|d| d.0.clone());
                    desktop(
                        Err(ui::startup_error::StartupFailure {
                            problem: Problem::from_error(&error),
                            detail,
                            data_dir,
                        }),
                        false,
                        None,
                        None,
                    )?;
                }
            }
            return Ok(());
        }
        #[cfg(all(feature = "web-shell", not(feature = "desktop")))]
        {
            let _ = locked;
            return shell::run_after_elevation(
                waited_boot,
                options.data_dir,
                options.auto_activate,
            );
        }
        #[cfg(not(any(feature = "desktop", feature = "web-shell")))]
        {
            let _ = (waited_boot, locked);
            return Ok(());
        }
    }
    #[cfg(all(feature = "web-shell", not(feature = "desktop")))]
    if !options.headless {
        return shell::run(options.data_dir, options.minimized);
    }
    #[cfg(feature = "desktop")]
    if !options.headless && crate::tray::wake_existing(&options.data_dir) {
        return Ok(());
    }
    // A sign-in start where the boot service is installed: give it time to
    // answer, so a second listener is never opened beside it.
    #[cfg(feature = "desktop")]
    if options.minimized && !options.headless {
        if let Some(report) = wait_for_boot_service(&options.data_dir) {
            return desktop_remote(options.data_dir, report, true);
        }
    }
    #[cfg(feature = "desktop")]
    let boot_data_dir = options.data_dir.clone();
    #[cfg(all(feature = "desktop", target_os = "linux"))]
    if !options.headless {
        if !ui::render_env::has_linux_display() {
            anyhow::bail!("{}", crate::i18n::cli::no_display());
        }
        crate::system::prepare_x11_scale_factor();
    }
    if options.headless {
        let data_dir = options.data_dir.clone();
        let passphrase = if proxyfilter_core::PersistenceStore::new(&data_dir)
            .is_encrypted()
            .unwrap_or(false)
        {
            Some(crate::core::passphrase::resolve_cli_passphrase(false)?)
        } else {
            None
        };
        let boot = UnifiedCore::boot_process_with_passphrase(
            data_dir.clone(),
            passphrase.as_deref().map(String::as_str),
        );
        drop(passphrase);
        let core = boot?;
        let server = ipc::serve_headless(&core);
        if options.run_for.is_none() {
            crate::core::startup_scripts::spawn_boot_scripts(data_dir, false);
        }
        let result = core.wait_for_exit(options.run_for);
        drop(server);
        core.shutdown()?;
        return result;
    }
    #[cfg(feature = "desktop")]
    if proxyfilter_core::PersistenceStore::new(&options.data_dir)
        .is_encrypted()
        .unwrap_or(false)
        && crate::core::passphrase::env_passphrase_file().is_none()
    {
        if let Ok(report) = ipc::status(&options.data_dir, std::time::Duration::from_millis(500)) {
            return desktop_remote(options.data_dir, report, options.minimized);
        }
        #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
        return gui_bridge::run_unlock_host(
            options.data_dir,
            options.minimized,
            options.auto_activate,
        );
        #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
        return desktop_unlock(options.data_dir, options.minimized, options.auto_activate);
    }
    #[cfg(feature = "desktop")]
    let desktop_passphrase = if proxyfilter_core::PersistenceStore::new(&options.data_dir)
        .is_encrypted()
        .unwrap_or(false)
    {
        match crate::core::passphrase::resolve_cli_passphrase(false) {
            Ok(pw) => Some(pw),
            Err(error) => {
                desktop(
                    Err(ui::startup_error::StartupFailure {
                        problem: Problem::from_error(&error),
                        detail: None,
                        data_dir: boot_data_dir,
                    }),
                    false,
                    None,
                    None,
                )?;
                return Ok(());
            }
        }
    } else {
        None
    };
    #[cfg(feature = "desktop")]
    let mut boot = UnifiedCore::boot_desktop_with_passphrase(
        options.data_dir.clone(),
        desktop_passphrase.as_deref().map(String::as_str),
    );
    // Someone else holds the directory. A background instance is attached to;
    // a desktop one is asked to show its window. It may still be starting (no
    // window to wake yet) or closing (lock not released yet), so keep trying.
    #[cfg(feature = "desktop")]
    {
        let deadline = std::time::Instant::now() + HANDOVER_WAIT;
        while boot
            .as_ref()
            .is_err_and(|error| Problem::from_error(error).code() == "PF1001")
        {
            if let Ok(report) = ipc::status(&boot_data_dir, ipc::QUERY_TIMEOUT) {
                return desktop_remote(boot_data_dir, report, options.minimized);
            }
            if crate::tray::wake_existing(&boot_data_dir) {
                return Ok(());
            }
            if std::time::Instant::now() >= deadline {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(200));
            boot = UnifiedCore::boot_desktop_with_passphrase(
                options.data_dir.clone(),
                desktop_passphrase.as_deref().map(String::as_str),
            );
        }
    }
    #[cfg(feature = "desktop")]
    drop(desktop_passphrase);
    #[cfg(feature = "desktop")]
    match boot {
        Ok(core) => {
            #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
            gui_bridge::run_host(core, options.minimized, options.auto_activate)?;
            #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
            {
                desktop(
                    Ok(gui_bridge::client::UiCore::local(std::sync::Arc::clone(
                        &core,
                    ))),
                    options.minimized,
                    options.auto_activate,
                    None,
                )?;
                core.shutdown()?;
            }
        }
        Err(error) => {
            // A boot service that started first may hold files this user
            // cannot open; attach to it rather than report them.
            if let Ok(report) = ipc::status(&boot_data_dir, ipc::QUERY_TIMEOUT) {
                return desktop_remote(boot_data_dir, report, options.minimized);
            }
            let detail = error
                .chain()
                .find_map(|e| e.downcast_ref::<proxyfilter_core::issue::ConfigDiagnostic>())
                .map(|d| d.0.clone());
            desktop(
                Err(ui::startup_error::StartupFailure {
                    problem: Problem::from_error(&error),
                    detail,
                    data_dir: boot_data_dir,
                }),
                false,
                None,
                None,
            )?;
        }
    }
    Ok(())
}

/// How long a launch waits on an instance that holds the data directory but
/// has no window to raise yet.
#[cfg(feature = "desktop")]
const HANDOVER_WAIT: std::time::Duration = std::time::Duration::from_secs(8);

/// The unlock and remote windows run without the shell that owns the tray.
/// This gives them the same relaunch wake, so a second launch raises them
/// instead of opening another. Take the handle out before the main window
/// spawns its own.
#[cfg(feature = "desktop")]
type WindowWake = std::rc::Rc<std::cell::RefCell<Option<tray::TrayHandle>>>;

#[cfg(feature = "desktop")]
fn single_window_wake(
    data_dir: &std::path::Path,
    window: gpui_kit::AnyWindowHandle,
    cx: &mut gpui_kit::App,
) -> WindowWake {
    let (events, received) = std::sync::mpsc::channel();
    tray::register_show_signal(events.clone());
    let labels = tray::TrayLabels {
        tip: "ProxyFilterGUI",
        open: i18n::shell::tray_open(),
        hide: i18n::shell::tray_hide(),
        restart_gui: "",
        exit: i18n::shell::tray_exit(),
    };
    let wake = WindowWake::new(std::cell::RefCell::new(tray::TrayHandle::spawn(
        labels,
        tray::instance_tag(data_dir),
        events,
    )));
    cx.spawn(async move |cx| loop {
        cx.background_executor()
            .timer(std::time::Duration::from_millis(200))
            .await;
        match received.try_recv() {
            Ok(tray::TrayEvent::Show(token)) => {
                let _ = window.update(cx, |_, window, _| {
                    if let Some(hwnd) = system::hwnd_of(window) {
                        system::show_hwnd(hwnd);
                    }
                    system::activate_window(window, token.as_deref());
                });
            }
            Ok(tray::TrayEvent::RestartGui) => {
                let _ = window.update(cx, |_, window, _| {
                    if let Some(hwnd) = system::hwnd_of(window) {
                        system::show_hwnd(hwnd);
                    }
                    system::activate_window(window, None);
                });
            }
            Ok(tray::TrayEvent::Hide) => {
                let _ = window.update(cx, |_, window, _| window.minimize_window());
            }
            Ok(tray::TrayEvent::Exit) => cx.update(|cx| cx.quit()),
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
            Err(std::sync::mpsc::TryRecvError::Disconnected) => break,
        }
    })
    .detach();
    // Removes the tray icon when the window is closed instead.
    let quitting = WindowWake::clone(&wake);
    cx.on_app_quit(move |_| {
        quitting.borrow_mut().take();
        std::future::ready(())
    })
    .detach();
    wake
}

/// How long a sign-in start waits for the boot service to answer.
#[cfg(feature = "desktop")]
const BOOT_SERVICE_WAIT: std::time::Duration = std::time::Duration::from_secs(20);

/// The status of the boot service serving `data_dir`, waiting while it is
/// still coming up. `None` when it is not there to wait for.
#[cfg(feature = "desktop")]
fn wait_for_boot_service(
    data_dir: &std::path::Path,
) -> Option<proxyfilter_core::ipc::StatusReport> {
    use crate::service::ServiceState;
    if !crate::service::is_boot_service_enabled() {
        return None;
    }
    let deadline = std::time::Instant::now() + BOOT_SERVICE_WAIT;
    loop {
        if let Ok(report) = ipc::status(data_dir, ipc::QUERY_TIMEOUT) {
            return Some(report);
        }
        let coming = matches!(
            crate::service::query_status(),
            ServiceState::Running | ServiceState::Pending
        );
        if !coming || std::time::Instant::now() >= deadline {
            return None;
        }
        std::thread::sleep(std::time::Duration::from_millis(500));
    }
}

/// The client window of a background instance, when there is one.
#[cfg(feature = "desktop")]
type ClientWindow = std::rc::Rc<std::cell::RefCell<Option<gpui_kit::AnyWindowHandle>>>;

/// Remote control mode: the data directory belongs to a background instance
/// that exposes the control channel, so this program only forwards commands.
/// It lives in the tray, and a `minimized` start opens no window at all.
/// Quitting it leaves the background instance running.
#[cfg(feature = "desktop")]
fn desktop_remote(
    data_dir: std::path::PathBuf,
    report: proxyfilter_core::ipc::StatusReport,
    minimized: bool,
) -> Result<()> {
    use gpui_kit::*;
    use std::cell::RefCell;
    use std::rc::Rc;

    // The directory is not ours to open, but its preferences are still readable.
    let language = proxyfilter_core::PersistenceStore::new(&data_dir)
        .load_preferences_with_warning()
        .map(|(prefs, _)| prefs.language)
        .unwrap_or(proxyfilter_core::Language::System);
    i18n::activate(language);
    let launch_error = Rc::new(RefCell::new(None));
    let failure = Rc::clone(&launch_error);
    let application = ui::zoom::application()
        .with_assets(ui::assets::ProductAssets)
        .with_quit_mode(gpui_kit::QuitMode::Explicit);
    application.on_reopen(|_| crate::tray::request_show());
    let run_result = ui::d3d_guard::run_with_graphics_guard(|| {
        application.run(move |cx| {
            gpui_kit::init(cx);
            ui::appearance::keep_left_to_right(cx);
            #[cfg(target_os = "macos")]
            {
                gpui_kit::actions!(desktop_unlock_menu, [QuitApplication]);
                cx.bind_keys([gpui_kit::KeyBinding::new("cmd-q", QuitApplication, None)]);
                cx.on_action(|_: &QuitApplication, cx| {
                    if !crate::tray::request_exit() {
                        cx.quit();
                    }
                });
                cx.set_menus([gpui_kit::Menu::new("ProxyFilterGUI").items([
                    gpui_kit::MenuItem::action(i18n::ipc::tray_exit_client(), QuitApplication),
                ])]);
            }
            ui::appearance::install_surface(cx);
            gpui_kit::component::set_locale(crate::i18n::current().tag());
            let (events, received) = std::sync::mpsc::channel();
            tray::register_show_signal(events.clone());
            let labels = tray::TrayLabels {
                tip: "ProxyFilterGUI",
                open: i18n::shell::tray_open(),
                hide: i18n::shell::tray_hide(),
                restart_gui: "",
                exit: i18n::ipc::tray_exit_client(),
            };
            let icon = Rc::new(RefCell::new(tray::TrayHandle::spawn(
                labels,
                tray::instance_tag(&data_dir),
                events,
            )));
            let visible = {
                let icon = Rc::clone(&icon);
                move || icon.borrow().as_ref().is_some_and(tray::TrayHandle::visual)
            };
            let window = ClientWindow::default();
            // Closing the window leaves the tray icon; without one, it ends
            // the program.
            let still_reachable = visible.clone();
            cx.on_window_closed(move |cx, _| {
                if cx.windows().is_empty() && !still_reachable() {
                    cx.quit();
                }
            })
            .detach();
            let open = {
                let window = Rc::clone(&window);
                let data_dir = data_dir.clone();
                move |minimize: bool, cx: &mut App| {
                    let prefs = ui::prefs::UiPrefs {
                        backdrop: ui::prefs::BackdropChoice::Solid,
                        ..Default::default()
                    };
                    ui::appearance::apply(prefs.theme, None, cx);
                    let mut options = main_window_options(&prefs, cx);
                    options.window_bounds =
                        Some(WindowBounds::Windowed(startup_error_window_bounds(cx)));
                    small_title_row(&mut options);
                    let slot = Rc::clone(&window);
                    let data_dir = data_dir.clone();
                    let report = report.clone();
                    let failure = Rc::clone(&failure);
                    let build = move |window: &mut Window, cx: &mut App| {
                        let dark = ui::appearance::apply(prefs.theme, Some(window), cx);
                        ui::appearance::apply_backdrop(window, prefs.backdrop, cx);
                        ui::appearance::frame(window, dark);
                        ui::appearance::apply_window_icon(window);
                        window.set_window_title(crate::i18n::ipc::window_title());
                        #[cfg(target_os = "linux")]
                        ui::claim_x11_frame(window, prefs.system_frame);
                        slot.replace(Some(window.window_handle()));
                        if minimize {
                            window.minimize_window();
                        }
                        cx.new(|cx| ui::remote::RemoteView::new(data_dir, report, cx))
                    };
                    ui::window_open::open_then(options, cx, build, move |opened, cx| {
                        if opened.is_err() {
                            let problem = Problem::new(crate::i18n::cli::window_error, "PF1107");
                            *failure.borrow_mut() = Some(anyhow::Error::new(problem));
                            cx.quit();
                        }
                    });
                }
            };
            let tray_started = icon.borrow().is_some();
            if !minimized || !tray_started {
                open(minimized, cx);
            }
            // Removes the tray icon on the way out.
            let quitting = Rc::clone(&icon);
            cx.on_app_quit(move |_| {
                quitting.borrow_mut().take();
                std::future::ready(())
            })
            .detach();
            let data_dir = data_dir.clone();
            cx.spawn(async move |cx| {
                let mut ticks = 0u32;
                loop {
                    cx.background_executor()
                        .timer(std::time::Duration::from_millis(200))
                        .await;
                    // The icon shows what the background instance is doing.
                    if ticks == 0 {
                        let dir = data_dir.clone();
                        let state = cx
                            .background_executor()
                            .spawn(async move { ipc::status(&dir, ipc::QUERY_TIMEOUT) })
                            .await;
                        if let Some(icon) = icon.borrow().as_ref() {
                            icon.update_status(client_tray_status(state.ok().map(|s| s.listener)));
                        }
                    }
                    ticks = (ticks + 1) % 25;
                    let event = match received.try_recv() {
                        Ok(event) => event,
                        Err(std::sync::mpsc::TryRecvError::Empty) => continue,
                        Err(std::sync::mpsc::TryRecvError::Disconnected) => break,
                    };
                    let current = *window.borrow();
                    match event {
                        tray::TrayEvent::Show(token) => {
                            let shown = current.is_some_and(|handle| {
                                handle
                                    .update(cx, |_, window, _| {
                                        if let Some(hwnd) = system::hwnd_of(window) {
                                            system::show_hwnd(hwnd);
                                        }
                                        system::activate_window(window, token.as_deref());
                                    })
                                    .is_ok()
                            });
                            if !shown {
                                cx.update(|cx| {
                                    open(false, cx);
                                    #[cfg(target_os = "macos")]
                                    system::activate_app();
                                });
                            }
                        }
                        tray::TrayEvent::RestartGui => {
                            if let Some(handle) = current {
                                let _ = handle.update(cx, |_, window, _| window.remove_window());
                            }
                            cx.update(|cx| {
                                open(false, cx);
                                #[cfg(target_os = "macos")]
                                system::activate_app();
                            });
                        }
                        tray::TrayEvent::Hide => {
                            if let Some(handle) = current {
                                let keep = visible();
                                let _ = handle.update(cx, |_, window, _| {
                                    if keep {
                                        window.remove_window();
                                    } else {
                                        window.minimize_window();
                                    }
                                });
                            }
                        }
                        tray::TrayEvent::Exit => cx.update(|cx| cx.quit()),
                    }
                }
            })
            .detach();
        });
    });
    run_result?;
    if let Some(error) = launch_error.take() {
        ui::d3d_guard::notify_window_error(&error);
        return Err(error);
    }
    Ok(())
}

#[cfg(feature = "desktop")]
fn client_tray_status(listener: Option<proxyfilter_core::ipc::ListenerState>) -> tray::TrayStatus {
    use proxyfilter_core::ipc::ListenerState;
    match listener {
        Some(ListenerState::Running) => tray::TrayStatus::Running,
        Some(ListenerState::Degraded) => tray::TrayStatus::Degraded,
        _ => tray::TrayStatus::Idle,
    }
}

/// Opening frame for the desktop window: the saved frame when it still fits a
/// connected display, otherwise a default-size window centered on the primary
/// display. Sizes never exceed the target screen, so small laptops and scaled
/// displays always get a fully reachable window.
#[cfg(feature = "desktop")]
pub(crate) fn initial_window_bounds(
    prefs: &ui::prefs::UiPrefs,
    cx: &gpui_kit::App,
) -> gpui_kit::Bounds<gpui_kit::Pixels> {
    use gpui_kit::{point, px, size, Bounds, Pixels};
    const DEFAULT_W: f32 = 1200.;
    const DEFAULT_H: f32 = 780.;
    const MIN_W: f32 = 760.;
    const MIN_H: f32 = 540.;

    let displays = cx.displays();
    let primary = cx.primary_display().or_else(|| displays.first().cloned());
    let fit_size = |w: f32, h: f32, sw: f32, sh: f32| -> (f32, f32) {
        let max_w = (sw - 48.).max(320.);
        let max_h = (sh - 64.).max(240.);
        (
            w.min(max_w).max(MIN_W.min(max_w)),
            h.min(max_h).max(MIN_H.min(max_h)),
        )
    };
    let default_frame = || -> Bounds<Pixels> {
        let (sw, sh) = primary
            .as_ref()
            .map(|d| {
                let b = d.bounds();
                (f32::from(b.size.width), f32::from(b.size.height))
            })
            .unwrap_or((1920., 1080.));
        let (w, h) = fit_size(DEFAULT_W, DEFAULT_H, sw, sh);
        Bounds::centered(None, size(px(w), px(h)), cx)
    };

    let Some(geo) = prefs.window_geometry else {
        return default_frame();
    };
    // Largest-intersection display decides where the saved frame lands.
    let mut best: Option<(f32, Bounds<Pixels>)> = None;
    for display in &displays {
        let db = display.bounds();
        let dx = f32::from(db.origin.x);
        let dy = f32::from(db.origin.y);
        let dw = f32::from(db.size.width);
        let dh = f32::from(db.size.height);
        let ix = (f32::min(geo.x as f32 + geo.width as f32, dx + dw) - f32::max(geo.x as f32, dx))
            .max(0.);
        let iy = (f32::min(geo.y as f32 + geo.height as f32, dy + dh) - f32::max(geo.y as f32, dy))
            .max(0.);
        let area = ix * iy;
        if area > best.as_ref().map(|b| b.0).unwrap_or(0.) {
            best = Some((area, db));
        }
    }
    let Some((area, db)) = best else {
        return default_frame();
    };
    // At least a usable corner must remain visible on today's displays.
    if area < 320. * 240. {
        return default_frame();
    }
    let dx = f32::from(db.origin.x);
    let dy = f32::from(db.origin.y);
    let dw = f32::from(db.size.width);
    let dh = f32::from(db.size.height);
    let (w, h) = fit_size(geo.width as f32, geo.height as f32, dw, dh);
    let x = (geo.x as f32).clamp(dx, (dx + dw - w).max(dx));
    let y = (geo.y as f32).clamp(dy, (dy + dh - h).max(dy));
    Bounds {
        origin: point(px(x), px(y)),
        size: size(px(w), px(h)),
    }
}

#[cfg(feature = "desktop")]
pub(crate) fn main_window_options(
    prefs: &ui::prefs::UiPrefs,
    cx: &gpui_kit::App,
) -> gpui_kit::WindowOptions {
    use gpui_kit::component::TitleBar;
    use gpui_kit::*;

    ui::accent::set_choice(prefs.accent);

    let window_bounds = initial_window_bounds(prefs, cx);
    #[cfg(target_os = "linux")]
    let window_icon = image::load_from_memory_with_format(
        include_bytes!("../resources/icons/logo-128.png"),
        image::ImageFormat::Png,
    )
    .ok()
    .map(|icon| std::sync::Arc::new(icon.into_rgba8()));
    #[cfg(not(target_os = "linux"))]
    let window_icon = None;
    #[cfg_attr(not(target_os = "macos"), allow(unused_mut))]
    let mut options = WindowOptions {
        app_id: cfg!(target_os = "linux").then(|| "proxyfiltergui".to_owned()),
        icon: window_icon,
        window_bounds: Some(WindowBounds::Windowed(window_bounds)),
        window_min_size: Some(size(
            px(ui::tokens::MIN_WINDOW.0),
            px(ui::tokens::MIN_WINDOW.1),
        )),
        window_background: ui::appearance::window_background(prefs.backdrop),
        // The app draws its own title bar and buttons (`ui::shell::frame`).
        // Linux can hand the frame to the window manager from Settings.
        #[cfg(target_os = "linux")]
        window_decorations: Some(ui::frame_decorations(prefs.system_frame)),
        ..TitleBar::window_options()
    };
    // macOS keeps its traffic lights inside our title row, vertically
    // centered in the 48px bar.
    #[cfg(target_os = "macos")]
    if let Some(bar) = options.titlebar.as_mut() {
        bar.traffic_light_position = Some(point(px(13.), px(17.)));
    }
    options
}

/// The unlock, remote and startup error windows have a 36px title row, so the
/// traffic lights sit higher there.
#[cfg(feature = "desktop")]
fn small_title_row(_options: &mut gpui_kit::WindowOptions) {
    #[cfg(target_os = "macos")]
    if let Some(bar) = _options.titlebar.as_mut() {
        bar.traffic_light_position = Some(gpui_kit::point(gpui_kit::px(9.), gpui_kit::px(11.)));
    }
}

#[cfg(feature = "desktop")]
fn startup_error_window_bounds(cx: &gpui_kit::App) -> gpui_kit::Bounds<gpui_kit::Pixels> {
    use gpui_kit::{px, size, Bounds};
    let primary = cx
        .primary_display()
        .or_else(|| cx.displays().first().cloned());
    let (sw, sh) = primary
        .as_ref()
        .map(|d| {
            let b = d.bounds();
            (f32::from(b.size.width), f32::from(b.size.height))
        })
        .unwrap_or((1920., 1080.));
    let w = 780.0_f32.min((sw - 48.).max(360.));
    let h = 580.0_f32.min((sh - 64.).max(320.));
    Bounds::centered(None, size(px(w), px(h)), cx)
}

#[cfg(feature = "desktop")]
fn unlock_window_bounds(cx: &gpui_kit::App) -> gpui_kit::Bounds<gpui_kit::Pixels> {
    use gpui_kit::{px, size, Bounds};
    let primary = cx
        .primary_display()
        .or_else(|| cx.displays().first().cloned());
    let (sw, sh) = primary
        .as_ref()
        .map(|d| {
            let b = d.bounds();
            (f32::from(b.size.width), f32::from(b.size.height))
        })
        .unwrap_or((1920., 1080.));
    // The window grows with the interface zoom so its form still fits.
    let zoom = ui::zoom::factor().max(1.);
    let w = (600.0_f32 * zoom).min((sw - 48.).max(360.));
    let h = (440.0_f32 * zoom).min((sh - 64.).max(300.));
    Bounds::centered(None, size(px(w), px(h)), cx)
}

#[cfg(feature = "desktop")]
fn open_main_window(
    core: std::sync::Arc<gui_bridge::client::UiCore>,
    prefs: ui::prefs::UiPrefs,
    minimized: bool,
    auto_activate: Option<crate::elevation::ElevationTarget>,
    #[cfg_attr(not(target_os = "linux"), allow(unused_variables))] activation_token: Option<String>,
    cx: &mut gpui_kit::App,
    then: impl FnOnce(gpui_kit::Result<()>, &mut gpui_kit::App) + 'static,
) {
    use gpui_kit::*;
    use ui::ProxyFilterApp;
    if let Some(local) = core.local_core().cloned() {
        #[cfg(unix)]
        local.stop_on_signal();
        #[cfg(windows)]
        local.stop_on_session_end();
        cx.on_app_quit(move |_| {
            let _ = local.shutdown();
            std::future::ready(())
        })
        .detach();
    } else if core.is_remote() {
        cx.on_app_quit(move |cx| {
            let entity = cx
                .try_global::<ui::MainWindowState>()
                .and_then(|state| state.entity.clone());
            if let Some(entity) = entity {
                entity.update(cx, |app, cx| app.prepare_remote_exit(cx));
            }
            std::future::ready(())
        })
        .detach();
    }
    // Before the window opens, so its first frame is already zoomed.
    ui::zoom::set(prefs.ui_scale);
    let options = main_window_options(&prefs, cx);
    let boot_scripts_dir =
        (minimized && core.local_core().is_some()).then(|| core.data_dir.clone());
    let title = "ProxyFilterGUI";
    let build = move |window: &mut Window, cx: &mut App| {
        let dark = ui::appearance::apply(prefs.theme, Some(window), cx);
        ui::appearance::apply_backdrop(window, prefs.backdrop, cx);
        ui::appearance::frame(window, dark);
        ui::appearance::apply_window_icon(window);
        ui::appearance::always_on_top(window, prefs.always_on_top);
        ui::zoom::apply(prefs.ui_scale, window, cx);
        window.set_window_title(title);
        #[cfg(target_os = "linux")]
        ui::claim_x11_frame(window, prefs.system_frame);
        if minimized {
            window.minimize_window();
        } else {
            #[cfg(all(feature = "desktop", target_os = "macos"))]
            crate::system::activate_app();
            #[cfg(target_os = "linux")]
            if let Some(token) = activation_token.as_deref() {
                crate::system::activate_window(window, Some(token));
            }
        }
        cx.new(|cx| ProxyFilterApp::new(core, auto_activate, window, cx))
    };
    ui::window_open::open_then(options, cx, build, move |opened, cx| {
        let opened = opened.map(|entity| {
            cx.default_global::<ui::MainWindowState>().entity = Some(entity);
            if let Some(data_dir) = boot_scripts_dir {
                crate::core::startup_scripts::spawn_boot_scripts(data_dir, false);
            }
        });
        then(opened, cx);
    });
}

#[cfg(all(
    feature = "desktop",
    not(any(windows, target_os = "linux", target_os = "macos"))
))]
fn desktop_unlock(
    data_dir: std::path::PathBuf,
    minimized: bool,
    auto_activate: Option<crate::elevation::ElevationTarget>,
) -> Result<()> {
    use gpui_kit::*;
    use std::cell::RefCell;
    use std::rc::Rc;

    let launch_error = Rc::new(RefCell::new(None));
    let failure = Rc::clone(&launch_error);
    let unlocked_core: Rc<RefCell<Option<std::sync::Arc<UnifiedCore>>>> =
        Rc::new(RefCell::new(None));
    let unlocked_slot = Rc::clone(&unlocked_core);
    let application = ui::zoom::application()
        .with_assets(ui::assets::ProductAssets)
        .with_quit_mode(gpui_kit::QuitMode::Explicit);
    application.on_reopen(|_| crate::tray::request_show());
    let run_result = ui::d3d_guard::run_with_graphics_guard(|| {
        application.run(move |cx| {
            gpui_kit::init(cx);
            ui::appearance::keep_left_to_right(cx);
            #[cfg(target_os = "macos")]
            {
                gpui_kit::actions!(desktop_unlock_menu, [QuitApplication]);
                cx.bind_keys([gpui_kit::KeyBinding::new("cmd-q", QuitApplication, None)]);
                cx.on_action(|_: &QuitApplication, cx| {
                    if !crate::tray::request_exit() {
                        cx.quit();
                    }
                });
                cx.set_menus([gpui_kit::Menu::new("ProxyFilterGUI").items([
                    gpui_kit::MenuItem::action(crate::i18n::shell::tray_exit(), QuitApplication),
                ])]);
            }
            ui::appearance::install_surface(cx);
            if let Ok((lang_prefs, _)) =
                proxyfilter_core::PersistenceStore::new(&data_dir).load_preferences_with_warning()
            {
                i18n::activate(lang_prefs.language);
            }
            gpui_kit::component::set_locale(crate::i18n::current().tag());
            let prefs = ui::prefs::UiPrefs::load(&data_dir);
            ui::appearance::apply(prefs.theme, None, cx);
            cx.on_window_closed(|cx, _| {
                let hidden_in_tray = cx
                    .try_global::<ui::MainWindowState>()
                    .is_some_and(|state| state.hidden_window);
                if cx.windows().is_empty() && !hidden_in_tray {
                    cx.quit();
                }
            })
            .detach();

            let title = "ProxyFilterGUI";
            ui::zoom::set(prefs.ui_scale);
            let mut options = main_window_options(&prefs, cx);
            options.window_bounds = Some(WindowBounds::Windowed(unlock_window_bounds(cx)));
            small_title_row(&mut options);
            options.window_min_size = Some(size(px(460.), px(360.)));
            let view_prefs = prefs.clone();
            let view_dir = data_dir.clone();
            let slot = Rc::clone(&unlocked_slot);
            let unlock_failure = Rc::clone(&failure);
            let build = move |window: &mut Window, cx: &mut App| {
                let dark = ui::appearance::apply(view_prefs.theme, Some(window), cx);
                ui::appearance::apply_backdrop(window, view_prefs.backdrop, cx);
                ui::appearance::frame(window, dark);
                ui::appearance::apply_window_icon(window);
                ui::zoom::apply(view_prefs.ui_scale, window, cx);
                window.set_window_title(title);
                #[cfg(target_os = "linux")]
                ui::claim_x11_frame(window, view_prefs.system_frame);
                let main_prefs = view_prefs.clone();
                let wake = single_window_wake(&view_dir, window.window_handle(), cx);
                cx.new(|cx| {
                    ui::unlock::UnlockView::new(
                        view_dir,
                        view_prefs,
                        window,
                        cx,
                        move |core, win, cx| {
                            let unlock_window = win.window_handle();
                            let slot = Rc::clone(&slot);
                            let unlock_failure = Rc::clone(&unlock_failure);
                            wake.borrow_mut().take();
                            let ui_core =
                                gui_bridge::client::UiCore::local(std::sync::Arc::clone(&core));
                            open_main_window(
                                ui_core,
                                main_prefs.clone(),
                                minimized,
                                auto_activate,
                                None,
                                cx,
                                move |opened_main, cx| {
                                    if opened_main.is_ok() {
                                        *slot.borrow_mut() = Some(core);
                                        let _ = unlock_window
                                            .update(cx, |_, window, _| window.remove_window());
                                    } else {
                                        // Release the data-dir lock and background threads
                                        // immediately and surface the window-creation failure.
                                        let _ = core.shutdown();
                                        *unlock_failure.borrow_mut() = Some(anyhow::Error::new(
                                            Problem::new(crate::i18n::cli::window_error, "PF1107"),
                                        ));
                                        cx.quit();
                                    }
                                },
                            );
                        },
                    )
                })
            };
            ui::window_open::open_then(options, cx, build, move |opened, cx| {
                if opened.is_err() {
                    *failure.borrow_mut() = Some(anyhow::Error::new(Problem::new(
                        crate::i18n::cli::window_error,
                        "PF1107",
                    )));
                    cx.quit();
                }
            });
        });
    });
    if let Some(core) = unlocked_core.take() {
        core.shutdown()?;
    }
    run_result?;
    if let Some(error) = launch_error.take() {
        ui::d3d_guard::notify_window_error(&error);
        return Err(error);
    }
    Ok(())
}

/// Entrypoint for the isolated `--ui-client` GPUI window process.
#[cfg(feature = "desktop")]
pub(crate) fn desktop_client(
    core: std::sync::Arc<gui_bridge::client::UiCore>,
    auto_activate: Option<crate::elevation::ElevationTarget>,
    activation_token: Option<String>,
) -> Result<()> {
    let report = std::sync::Arc::clone(&core);
    let result = desktop(Ok(core), false, auto_activate, activation_token);
    if result.is_err() {
        report.report_exit_intent(gui_bridge::GuiExitIntent::GraphicsInitFailed);
    }
    result
}

/// Entrypoint for the short-lived `--ui-unlock` window process talking to Host.
#[cfg(feature = "desktop")]
pub(crate) fn desktop_unlock_remote(
    bootstrap: gui_bridge::protocol::UnlockBootstrap,
) -> Result<()> {
    use gpui_kit::*;
    use std::cell::RefCell;
    use std::rc::Rc;

    let launch_error = Rc::new(RefCell::new(None));
    let failure = Rc::clone(&launch_error);
    let data_dir = bootstrap.data_dir.clone();
    let application = ui::zoom::application()
        .with_assets(ui::assets::ProductAssets)
        .with_quit_mode(gpui_kit::QuitMode::Explicit);
    application.on_reopen(|_| crate::tray::request_show());
    let run_result = ui::d3d_guard::run_with_graphics_guard(|| {
        application.run(move |cx| {
            gpui_kit::init(cx);
            ui::appearance::keep_left_to_right(cx);
            #[cfg(target_os = "macos")]
            {
                gpui_kit::actions!(desktop_unlock_remote_menu, [QuitApplication]);
                cx.bind_keys([gpui_kit::KeyBinding::new("cmd-q", QuitApplication, None)]);
                cx.on_action(|_: &QuitApplication, cx| cx.quit());
                cx.set_menus([gpui_kit::Menu::new("ProxyFilterGUI").items([
                    gpui_kit::MenuItem::action(crate::i18n::shell::tray_exit(), QuitApplication),
                ])]);
            }
            ui::appearance::install_surface(cx);
            gpui_kit::component::set_locale(crate::i18n::current().tag());
            let prefs = ui::prefs::UiPrefs::load(&data_dir);
            ui::appearance::apply(prefs.theme, None, cx);
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();

            let title = "ProxyFilterGUI";
            ui::zoom::set(prefs.ui_scale);
            let mut options = main_window_options(&prefs, cx);
            options.window_bounds = Some(WindowBounds::Windowed(unlock_window_bounds(cx)));
            small_title_row(&mut options);
            options.window_min_size = Some(size(px(460.), px(360.)));
            let view_prefs = prefs.clone();
            let view_dir = data_dir.clone();
            let unlock_failure = Rc::clone(&failure);
            let build = move |window: &mut Window, cx: &mut App| {
                let dark = ui::appearance::apply(view_prefs.theme, Some(window), cx);
                ui::appearance::apply_backdrop(window, view_prefs.backdrop, cx);
                ui::appearance::frame(window, dark);
                ui::appearance::apply_window_icon(window);
                ui::zoom::apply(view_prefs.ui_scale, window, cx);
                window.set_window_title(title);
                #[cfg(target_os = "macos")]
                crate::system::activate_app();
                #[cfg(target_os = "linux")]
                ui::claim_x11_frame(window, view_prefs.system_frame);
                let wake = single_window_wake(&view_dir, window.window_handle(), cx);
                let boot = bootstrap.clone();
                cx.new(|cx| {
                    ui::unlock::UnlockView::new_remote(
                        view_dir,
                        view_prefs,
                        window,
                        cx,
                        move |passphrase| gui_bridge::client::unlock_over_bridge(&boot, passphrase),
                        move |win, cx| {
                            wake.borrow_mut().take();
                            let _ = unlock_failure;
                            win.remove_window();
                            cx.quit();
                        },
                    )
                })
            };
            ui::window_open::open_then(options, cx, build, move |opened, cx| {
                if opened.is_err() {
                    *failure.borrow_mut() = Some(anyhow::Error::new(Problem::new(
                        crate::i18n::cli::window_error,
                        "PF1107",
                    )));
                    cx.quit();
                }
            });
        });
    });
    run_result?;
    if let Some(error) = launch_error.take() {
        ui::d3d_guard::notify_window_error(&error);
        return Err(error);
    }
    Ok(())
}

#[cfg(feature = "desktop")]
fn desktop(
    boot: Result<std::sync::Arc<gui_bridge::client::UiCore>, ui::startup_error::StartupFailure>,
    minimized: bool,
    auto_activate: Option<crate::elevation::ElevationTarget>,
    activation_token: Option<String>,
) -> Result<()> {
    use gpui_kit::*;
    use std::cell::RefCell;
    use std::rc::Rc;

    let launch_error = Rc::new(RefCell::new(None));
    let failure = Rc::clone(&launch_error);
    let application = ui::zoom::application()
        .with_assets(ui::assets::ProductAssets)
        .with_quit_mode(gpui_kit::QuitMode::Explicit);
    // Dock icon / relaunch with no visible windows brings the window back from
    // the tray instead of doing nothing. In remote mode, wake the Host socket
    // because the Host owns the tray event loop.
    let reopen_dir = boot
        .as_ref()
        .ok()
        .filter(|core| core.is_remote())
        .map(|core| core.data_dir.clone());
    application.on_reopen(move |_| {
        if let Some(dir) = reopen_dir.as_deref() {
            let _ = crate::tray::wake_existing(dir);
        } else {
            crate::tray::request_show();
        }
    });
    let run_result = ui::d3d_guard::run_with_graphics_guard(|| {
        application.run(move |cx| {
            gpui_kit::init(cx);
            ui::appearance::keep_left_to_right(cx);
            // macOS citizenship: a real application menu so Cmd+Q works and the
            // menu bar shows this app instead of the previous frontmost one.
            // Remote mode saves prefs and reports ExitApp so Host shuts down too.
            #[cfg(target_os = "macos")]
            let quit_core = boot.as_ref().ok().cloned();
            #[cfg(target_os = "macos")]
            {
                gpui_kit::actions!(desktop_menu, [QuitApplication]);
                cx.bind_keys([gpui_kit::KeyBinding::new("cmd-q", QuitApplication, None)]);
                cx.on_action(move |_: &QuitApplication, cx| {
                    if let Some(core) = quit_core.as_ref().filter(|c| c.is_remote()) {
                        let entity = cx
                            .try_global::<ui::MainWindowState>()
                            .and_then(|state| state.entity.clone());
                        if let Some(entity) = entity {
                            entity.update(cx, |app, cx| app.prepare_remote_exit(cx));
                        } else {
                            core.report_exit_intent(gui_bridge::GuiExitIntent::ExitApp);
                        }
                        cx.quit();
                    } else if !crate::tray::request_exit() {
                        cx.quit();
                    }
                });
                cx.set_menus([gpui_kit::Menu::new("ProxyFilterGUI").items([
                    gpui_kit::MenuItem::action(crate::i18n::shell::tray_exit(), QuitApplication),
                ])]);
            }
            ui::appearance::install_surface(cx);
            gpui_kit::component::set_locale(crate::i18n::current().tag());
            let prefs = boot
                .as_ref()
                .ok()
                .map(|core| ui::initial_prefs(core))
                .unwrap_or_else(|| ui::prefs::UiPrefs {
                    backdrop: ui::prefs::BackdropChoice::Solid,
                    ..Default::default()
                });
            ui::appearance::apply(prefs.theme, None, cx);
            cx.on_window_closed(|cx, _| {
                let hidden_in_tray = cx
                    .try_global::<ui::MainWindowState>()
                    .is_some_and(|state| state.hidden_window);
                if cx.windows().is_empty() && !hidden_in_tray {
                    cx.quit();
                }
            })
            .detach();

            let title = "ProxyFilterGUI";
            let mut options = main_window_options(&prefs, cx);
            if boot.is_err() {
                options.window_bounds =
                    Some(WindowBounds::Windowed(startup_error_window_bounds(cx)));
                small_title_row(&mut options);
            }
            let owner = boot.as_ref().ok().cloned();
            let report = Rc::clone(&failure);
            let check = move |opened: gpui_kit::Result<()>, cx: &mut App| {
                if opened.is_err() {
                    let problem = Problem::new(crate::i18n::cli::window_error, "PF1107");
                    if let Some(core) = owner {
                        core.journal().record(problem.code());
                    }
                    *report.borrow_mut() = Some(anyhow::Error::new(problem));
                    cx.quit();
                }
            };
            match boot {
                Ok(core) => open_main_window(
                    core,
                    prefs,
                    minimized,
                    auto_activate,
                    activation_token,
                    cx,
                    check,
                ),
                Err(failure) => {
                    let build = move |window: &mut Window, cx: &mut App| {
                        let dark = ui::appearance::apply(prefs.theme, Some(window), cx);
                        ui::appearance::apply_backdrop(window, prefs.backdrop, cx);
                        ui::appearance::frame(window, dark);
                        ui::appearance::apply_window_icon(window);
                        window.set_window_title(title);
                        #[cfg(target_os = "linux")]
                        ui::claim_x11_frame(window, prefs.system_frame);
                        cx.new(|_| ui::startup_error::StartupErrorView::new(failure))
                    };
                    ui::window_open::open_then(options, cx, build, move |opened, cx| {
                        check(opened.map(|_| ()), cx)
                    });
                }
            }
        });
    });
    run_result?;
    if let Some(error) = launch_error.take() {
        ui::d3d_guard::notify_window_error(&error);
        return Err(error);
    }
    Ok(())
}
