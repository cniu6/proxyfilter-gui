#![cfg_attr(
    all(feature = "desktop", not(debug_assertions)),
    windows_subsystem = "windows"
)]

pub mod core;
#[cfg(feature = "desktop")]
mod format;
#[cfg(feature = "desktop")]
mod ui;

use crate::core::{cli, UnifiedCore};
use anyhow::Result;

fn main() -> Result<()> {
    let Some(options) = cli::Options::parse(std::env::args_os().skip(1))? else {
        println!("{}", cli::HELP);
        return Ok(());
    };
    tracing_subscriber::fmt()
        .with_env_filter("info")
        .with_writer(std::io::stderr)
        .init();

    let core = UnifiedCore::boot(options.data_dir)?;
    if options.headless {
        let result = core.wait_for_exit(options.run_for);
        core.active_engine.read().stop()?;
        core.flush_ledger();
        return result;
    }
    #[cfg(feature = "desktop")]
    desktop(core);
    Ok(())
}

#[cfg(feature = "desktop")]
fn desktop(core: std::sync::Arc<UnifiedCore>) {
    use gpui_kit::component::theme::{Theme, ThemeMode};
    use gpui_kit::*;
    use ui::ProxyFiterApp;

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
            if let Err(error) = gpui_kit::open_window(options, cx, move |window, cx| {
                window.set_window_title(title);
                cx.new(|cx| ProxyFiterApp::new(core, cx))
            }) {
                tracing::error!(%error, "Unable to open ProxyFiterGUI");
                cx.quit();
            }
        });
}
