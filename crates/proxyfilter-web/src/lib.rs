//! The web console's page: the desktop window's own code, compiled for a
//! browser. What the desktop reads from this computer comes over the console's
//! calls instead.
#![cfg(target_arch = "wasm32")]

#[path = "../../proxyfilter/src/i18n/mod.rs"]
mod i18n;
// `problem` has child files, which only resolve from inside its own folder.
#[path = "../../proxyfilter/src"]
mod shared {
    pub(crate) mod problem;
}
pub(crate) use shared::problem;
#[path = "../../proxyfilter/src/format.rs"]
mod format;
#[path = "../../proxyfilter/src/ui/mod.rs"]
mod ui;

mod core;
#[path = "../../proxyfilter/src/elevation.rs"]
mod elevation;
mod files;
mod kit_icons;
mod remote;
mod service;
mod system;
mod tray;
mod web;

pub(crate) const VERSION: &str = env!("PF_DISPLAY_VERSION");

/// Draw the window. The page hands over the font files the server's computer
/// draws it with.
#[wasm_bindgen::prelude::wasm_bindgen]
pub fn start(fonts: Vec<js_sys::Uint8Array>) -> Result<(), wasm_bindgen::JsValue> {
    gpui_kit::platform::web_init();
    proxyfilter_engine::answer_with(remote::call::<serde_json::Value>);
    let failed = |error: anyhow::Error| wasm_bindgen::JsValue::from_str(&error.to_string());
    let core = core::UnifiedCore::connect().map_err(failed)?;
    i18n::activate(core.preferences().language);
    let fonts: Vec<std::borrow::Cow<'static, [u8]>> =
        fonts.into_iter().map(|file| file.to_vec().into()).collect();

    let platform = gpui_kit::web::WebPlatform::new_with_backend_and_font_fallback(
        false,
        gpui_kit::web::WebBackendPreference::Auto,
        gpui_kit::web::CanvasFontFallback::EmojiAndCjk,
    );
    gpui_kit::Application::with_platform(ui::zoom::platform(std::rc::Rc::new(platform)))
        .with_assets(ui::assets::ProductAssets)
        .run(move |cx| open(core, fonts, cx));
    Ok(())
}

fn open(
    core: std::sync::Arc<core::UnifiedCore>,
    fonts: Vec<std::borrow::Cow<'static, [u8]>>,
    cx: &mut gpui_kit::App,
) {
    use gpui_kit::*;

    gpui_kit::init(cx);
    ui::appearance::keep_left_to_right(cx);
    ui::appearance::install_surface(cx);
    gpui_kit::component::set_locale(i18n::current().tag());
    if let Err(error) = cx.text_system().add_fonts(fonts) {
        tracing::warn!("fonts: {error}");
    }
    let prefs = ui::initial_prefs(&core);
    ui::appearance::apply(prefs.theme, None, cx);
    ui::zoom::set(prefs.ui_scale);
    let options = main_window_options(&prefs, cx);
    let shown = core.clone();
    let build = move |window: &mut Window, cx: &mut App| {
        ui::appearance::apply(prefs.theme, Some(window), cx);
        ui::appearance::apply_backdrop(window, prefs.backdrop, cx);
        ui::zoom::apply(prefs.ui_scale, window, cx);
        cx.new(|cx| ui::ProxyFilterApp::new(shown, None, window, cx))
    };
    ui::window_open::open_then(options, cx, build, |opened, cx| {
        if let Ok(entity) = opened {
            cx.default_global::<ui::MainWindowState>().entity = Some(entity);
        }
    });
    // Sync server polling with the window's refresh setting (default 1s) and
    // pause state. Wait for each reply before scheduling the next poll so slow
    // requests can never pile up concurrently.
    let mut ticks = 0u8;
    cx.spawn(async move |cx| loop {
        cx.background_executor()
            .timer(std::time::Duration::from_secs(1))
            .await;
        // Nothing to fetch or draw while the tab is out of sight.
        if web_sys::window()
            .and_then(|window| window.document())
            .is_some_and(|document| document.hidden())
        {
            ticks = 0;
            continue;
        }
        let Some(interval) = cx.update(|cx| ui::poll_interval(cx)) else {
            ticks = 0;
            continue;
        };
        ticks = ticks.saturating_add(1);
        if ticks < interval {
            continue;
        }
        ticks = 0;
        let (done, seen) = tokio::sync::oneshot::channel();
        core.poll(move || {
            let _ = done.send(());
        });
        let _ = seen.await;
        let _ = cx.update(|cx| cx.refresh_windows());
    })
    .detach();
}

/// The canvas fills the browser window, so there is nothing to place.
pub(crate) fn main_window_options(
    prefs: &ui::prefs::UiPrefs,
    _: &gpui_kit::App,
) -> gpui_kit::WindowOptions {
    ui::accent::set_choice(prefs.accent);
    gpui_kit::WindowOptions {
        window_background: ui::appearance::window_background(prefs.backdrop),
        ..gpui_kit::component::TitleBar::window_options()
    }
}
