//! Opening a window and acting on the outcome. GPUI opens windows on a later
//! turn of the event loop, so success or failure arrives in a callback.

use gpui_kit::{App, Entity, Render, Result, Window, WindowOptions};

/// Open a window and hand its content, or the platform's error, to `then`.
pub(crate) fn open_then<V: Render>(
    options: WindowOptions,
    cx: &mut App,
    build: impl FnOnce(&mut Window, &mut App) -> Entity<V> + 'static,
    then: impl FnOnce(Result<Entity<V>>, &mut App) + 'static,
) {
    let opening = gpui_kit::open_window(options, cx, build);
    cx.spawn(async move |cx| {
        let opened = opening.await.map(|(_, content)| content);
        cx.update(|cx| then(opened, cx));
    })
    .detach();
}
