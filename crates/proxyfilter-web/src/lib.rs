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
    proxyfilter_engine::answer_async_with(remote::call_async_value);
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
    // Coalesce async icon, Wi-Fi, and location-blocker arrivals into a single redraw.
    let wake_ui = std::sync::Arc::new(tokio::sync::Notify::new());
    core::install_wake_ui(wake_ui.clone());
    cx.spawn(async move |cx| loop {
        wake_ui.notified().await;
        cx.background_executor()
            .timer(std::time::Duration::from_millis(32))
            .await;
        cx.update(|cx| cx.refresh_windows());
    })
    .detach();

    // Unified server poll loop: drives both mirror updates and UI snapshot refreshes
    // once per interval so there are never duplicate 1 Hz redraws. Waits for each
    // reply before scheduling the next poll, slows down while unfocused, and wakes
    // immediately when switching to live views or regaining focus.
    let poll_signal = core.poll_signal();
    let mut ticks = 0u8;
    cx.spawn(async move |cx| loop {
        let woke_early = {
            let timer = cx
                .background_executor()
                .timer(std::time::Duration::from_secs(1));
            let woken = poll_signal.notified();
            tokio::pin!(timer, woken);
            tokio::select! {
                _ = &mut timer => false,
                _ = &mut woken => true,
            }
        };
        let document = web_sys::window().and_then(|window| window.document());
        if document.as_ref().is_some_and(|doc| doc.hidden()) {
            ticks = 0;
            continue;
        }
        let Some((interval, want_connections)) = cx.update(|cx| ui::poll_spec(cx)) else {
            ticks = 0;
            continue;
        };
        let unfocused = document
            .as_ref()
            .and_then(|doc| doc.has_focus().ok())
            .is_some_and(|focused| !focused);
        let effective = if unfocused { interval.max(4) } else { interval };
        if !woke_early {
            ticks = ticks.saturating_add(1);
            if ticks < effective {
                continue;
            }
        }
        ticks = 0;
        let (done, seen) = tokio::sync::oneshot::channel();
        core.poll_with(want_connections, move || {
            let _ = done.send(());
        });
        let _ = seen.await;
        cx.update(ui::on_mirror_updated);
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
