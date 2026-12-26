//! Text for the "paste" buttons.

use super::ProxyFilterApp;
use gpui_kit::{Context, Window};

/// Hand the clipboard's text to `then`, or nothing when it holds none.
///
/// The window reads it at once. A browser answers later, only when asked
/// during the click, and only on `127.0.0.1` or HTTPS; a refusal is reported
/// here, not to `then`.
pub(super) fn paste(
    app: &mut ProxyFilterApp,
    window: &mut Window,
    cx: &mut Context<ProxyFilterApp>,
    then: impl FnOnce(&mut ProxyFilterApp, Option<String>, &mut Window, &mut Context<ProxyFilterApp>)
        + 'static,
) {
    if !cfg!(target_arch = "wasm32") {
        let text = cx.read_from_clipboard().and_then(|item| item.text());
        then(app, text, window, cx);
        return;
    }
    let read = cx.read_from_clipboard_async();
    cx.spawn_in(window, async move |weak, cx| {
        let read = read.await;
        let _ = weak.update_in(cx, |app, window, cx| match read {
            Ok(item) => then(app, item.and_then(|item| item.text()), window, cx),
            Err(_) => {
                app.error(crate::i18n::web::clipboard_blocked());
                cx.notify();
            }
        });
    })
    .detach();
}
