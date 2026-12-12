#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod core;
mod format;
mod ui;

use crate::core::UnifiedCore;
use gpui_kit::component::theme::{Theme, ThemeMode};
use gpui_kit::*;
use std::path::PathBuf;
use std::sync::Arc;
use ui::ProxyFiterApp;

fn default_data_dir() -> PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
        .join("ProxyFiterGUI")
}

fn main() {
    tracing_subscriber::fmt()
        .with_env_filter("info,proxyfiter=debug")
        .init();

    let headless = std::env::args().any(|arg| arg == "--headless");
    let core = UnifiedCore::boot(default_data_dir()).expect("failed to boot ProxyFiter core");

    if headless {
        tracing::info!("Running ProxyFiter in --headless single-process mode (Ctrl+C to exit)");
        loop {
            std::thread::sleep(std::time::Duration::from_secs(60));
        }
    }

    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(move |cx| {
            gpui_kit::init(cx);
            Theme::change(ThemeMode::Dark, None, cx);

            let title_text = "ProxyFiterGUI — 单进程应用分流 · 高级防护 · 网卡不断链";
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                    None,
                    size(px(1280.), px(820.)),
                    cx,
                ))),
                titlebar: Some(TitlebarOptions {
                    title: Some(title_text.into()),
                    appears_transparent: false,
                    ..Default::default()
                }),
                ..Default::default()
            };

            let app_core = Arc::clone(&core);
            gpui_kit::open_window(options, cx, move |window, cx| {
                window.set_window_title(title_text);
                cx.new(|cx| ProxyFiterApp::new(Arc::clone(&app_core), cx))
            })
            .expect("failed to open ProxyFiterGUI window");
        });
}
