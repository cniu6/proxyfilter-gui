#![cfg_attr(
    all(windows, feature = "desktop", not(debug_assertions)),
    windows_subsystem = "windows"
)]

pub mod core;
#[cfg(feature = "desktop")]
mod format;
mod i18n;
mod journal;
mod problem;
mod service;
#[cfg(feature = "desktop")]
mod system;
#[cfg(feature = "desktop")]
mod tray;
#[cfg(feature = "desktop")]
mod ui;

use crate::core::{cli, UnifiedCore};
use crate::problem::Problem;
use anyhow::Result;
use std::process::ExitCode;

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            // The default Result termination handler would print the entire cause chain.
            let problem = Problem::from_error(&error);
            eprintln!("{problem} · {}", problem.code());
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<()> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    #[cfg(all(windows, feature = "desktop", not(debug_assertions)))]
    if args
        .iter()
        .any(|arg| arg == "--headless" || arg == "--help" || arg == "-h")
    {
        // GUI releases normally have no console. Piped and detached invocations can
        // legitimately lack one, so this is not a prerequisite to starting headless.
        let _ = proxyfilter_engine::platform::attach_parent_console();
    }
    // Read only an explicitly named data directory before parsing, so help and
    // malformed arguments never open or lock the user's real profile.
    i18n::activate(cli::explicit_language(&args).unwrap_or(proxyfilter_core::Language::System));
    let Some(options) = cli::Options::parse(args)? else {
        println!("{}", i18n::cli::help());
        return Ok(());
    };
    if options.is_default_dir {
        cli::migrate_legacy_data_dir_if_needed(&options.data_dir);
    }
    if options.service {
        return crate::service::run_dispatcher(options.data_dir);
    }
    #[cfg(feature = "desktop")]
    if !options.headless && crate::tray::wake_existing(&options.data_dir) {
        return Ok(());
    }
    let boot = if options.headless {
        UnifiedCore::boot_process(options.data_dir)
    } else {
        UnifiedCore::boot_desktop(options.data_dir)
    };
    if options.headless {
        let core = boot?;
        let result = core.wait_for_exit(options.run_for);
        core.shutdown()?;
        return result;
    }
    #[cfg(feature = "desktop")]
    match boot {
        Ok(core) => {
            desktop(Ok(std::sync::Arc::clone(&core)), options.minimized)?;
            core.shutdown()?;
        }
        Err(error) => {
            let problem = Problem::from_error(&error);
            desktop(Err(format!("{problem} · {}", problem.code())), false)?;
        }
    }
    Ok(())
}

#[cfg(feature = "desktop")]
fn desktop(boot: Result<std::sync::Arc<UnifiedCore>, String>, minimized: bool) -> Result<()> {
    use gpui_kit::component::{theme::ActiveTheme, TitleBar};
    use gpui_kit::*;
    use std::cell::RefCell;
    use std::rc::Rc;
    use ui::ProxyFilterApp;

    // Do not create an editable default profile when storage is unavailable or invalid.
    struct StartupError(String);
    impl Render for StartupError {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            div()
                .size_full()
                .flex()
                .flex_col()
                .p_8()
                .gap_4()
                .bg(cx.theme().background)
                .text_color(cx.theme().foreground)
                .child(crate::i18n::cli::startup_title())
                .child(self.0.clone())
                .child(crate::i18n::cli::startup_advice())
        }
    }

    let launch_error = Rc::new(RefCell::new(None));
    let failure = Rc::clone(&launch_error);
    gpui_kit::application()
        .with_assets(ui::assets::ProductAssets)
        .run(move |cx| {
            gpui_kit::init(cx);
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
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();

            let title = "ProxyFilterGUI";
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                    None,
                    size(px(1200.), px(780.)),
                    cx,
                ))),
                window_min_size: Some(size(px(760.), px(540.))),
                window_background: ui::appearance::window_background(prefs.backdrop),
                // Linux defaults to server-side decorations, which stacks the
                // desktop's title bar on top of ours. Ask to draw the frame
                // ourselves; GPUI falls back when the desktop cannot allow it.
                #[cfg(target_os = "linux")]
                window_decorations: Some(WindowDecorations::Client),
                ..TitleBar::window_options()
            };
            let owner = boot.as_ref().ok().cloned();
            let opened = match boot {
                Ok(core) => {
                    let on_quit = std::sync::Arc::clone(&core);
                    cx.on_app_quit(move |_| {
                        // Shutdown records failures under the directory lock. The owner
                        // retries after the event loop and reports a safe diagnostic.
                        let _ = on_quit.shutdown();
                        std::future::ready(())
                    })
                    .detach();
                    gpui_kit::open_window(options, cx, move |window, cx| {
                        let dark = ui::appearance::apply(prefs.theme, Some(window), cx);
                        ui::appearance::apply_backdrop(window, prefs.backdrop, cx);
                        ui::appearance::frame(window, dark);
                        ui::appearance::apply_window_icon(window);
                        ui::appearance::always_on_top(window, prefs.always_on_top);
                        ui::appearance::apply_scale(prefs.ui_scale, window, cx);
                        window.set_window_title(title);
                        if minimized {
                            window.minimize_window();
                        }
                        cx.new(|cx| ProxyFilterApp::new(core, window, cx))
                    })
                    .map(|_| ())
                }
                Err(message) => gpui_kit::open_window(options, cx, move |window, cx| {
                    let dark = ui::appearance::apply(prefs.theme, Some(window), cx);
                    ui::appearance::apply_backdrop(window, prefs.backdrop, cx);
                    ui::appearance::frame(window, dark);
                    ui::appearance::apply_window_icon(window);
                    window.set_window_title(title);
                    cx.new(|_| StartupError(message))
                })
                .map(|_| ()),
            };
            if opened.is_err() {
                let problem = Problem::new(crate::i18n::cli::window_error, "PF1107");
                if let Some(core) = owner {
                    core.journal().record(problem.code());
                }
                *failure.borrow_mut() = Some(anyhow::Error::new(problem));
                cx.quit();
            }
        });
    if let Some(error) = launch_error.take() {
        return Err(error);
    }
    Ok(())
}
