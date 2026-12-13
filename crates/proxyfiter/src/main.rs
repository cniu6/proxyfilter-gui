#![recursion_limit = "256"]
#![cfg_attr(
    all(windows, feature = "desktop", not(debug_assertions)),
    windows_subsystem = "windows"
)]

pub mod core;
mod i18n;
mod journal;
mod problem;
#[cfg(feature = "desktop")]
mod format;
#[cfg(feature = "desktop")]
mod ui;

use crate::core::{cli, UnifiedCore};
use anyhow::Result;

fn main() -> Result<()> {
    let args = std::env::args_os().skip(1);
    #[cfg(all(windows, feature = "desktop", not(debug_assertions)))]
    if std::env::args_os().any(|arg| arg == "--headless" || arg == "--help" || arg == "-h") {
        // GUI releases normally have no console. Piped and detached invocations can
        // legitimately lack one, so this is not a prerequisite to starting headless.
        let _ = proxyfiter_engine::platform::attach_parent_console();
    }
    let Some(options) = cli::Options::parse(args)? else {
        println!("{}", i18n::cli::help());
        return Ok(());
    };
    tracing_subscriber::fmt()
        .with_env_filter("info")
        .with_writer(std::io::stderr)
        .init();

    let boot = UnifiedCore::boot(options.data_dir);
    if options.headless {
        let core = boot?;
        let result = core.wait_for_exit(options.run_for);
        core.shutdown()?;
        return result;
    }
    #[cfg(feature = "desktop")]
    {
        desktop(boot.as_ref().cloned().map_err(|error| format!("{error:#}")))?;
        boot?.shutdown()?;
    }
    Ok(())
}

#[cfg(feature = "desktop")]
fn desktop(boot: Result<std::sync::Arc<UnifiedCore>, String>) -> Result<()> {
    use gpui_kit::component::theme::{ActiveTheme, Theme, ThemeMode};
    use gpui_kit::*;
    use std::cell::RefCell;
    use std::rc::Rc;
    use ui::ProxyFiterApp;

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
                .child("无法启动 ProxyFiterGUI")
                .child(self.0.clone())
                .child("请检查数据目录、配置与用量账本，确认没有其他实例占用后再重试。")
        }
    }

    let launch_error = Rc::new(RefCell::new(None));
    let failure = Rc::clone(&launch_error);
    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(move |cx| {
            gpui_kit::init(cx);
            Theme::change(ThemeMode::Dark, None, cx);
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();

            let title = "ProxyFiterGUI";
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                    None,
                    size(px(1200.), px(780.)),
                    cx,
                ))),
                window_min_size: Some(size(px(760.), px(540.))),
                titlebar: Some(TitlebarOptions {
                    title: Some(title.into()),
                    appears_transparent: false,
                    ..Default::default()
                }),
                ..Default::default()
            };
            let opened = match boot {
                Ok(core) => {
                    let on_quit = std::sync::Arc::clone(&core);
                    cx.on_app_quit(move |_| {
                        if let Err(error) = on_quit.shutdown() {
                            tracing::error!(%error, "关闭应用失败");
                        }
                        std::future::ready(())
                    })
                    .detach();
                    gpui_kit::open_window(options, cx, move |window, cx| {
                        window.set_window_title(title);
                        cx.new(|cx| ProxyFiterApp::new(core, window, cx))
                    })
                    .map(|_| ())
                }
                Err(message) => gpui_kit::open_window(options, cx, move |_, cx| {
                    cx.new(|_| StartupError(message))
                })
                .map(|_| ()),
            };
            if let Err(error) = opened {
                *failure.borrow_mut() = Some(error);
                cx.quit();
            }
        });
    if let Some(error) = launch_error.take() {
        return Err(error);
    }
    Ok(())
}
