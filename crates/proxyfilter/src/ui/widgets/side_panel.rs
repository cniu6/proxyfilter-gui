//! The details panel beside a table: one width for every page, sized by
//! dragging its leading edge.
use crate::i18n::desk;
use crate::ui::ProxyFilterApp;
use gpui_kit::component::{theme::ActiveTheme, tooltip::Tooltip};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

/// Space between a table and its panel; the edge to drag lies in it.
pub(crate) const GAP: Pixels = px(10.);

/// `inner` as the panel right of a table; it fills the panel's height.
pub(crate) fn beside(
    app: &ProxyFilterApp,
    inner: impl IntoElement,
    cx: &Context<ProxyFilterApp>,
) -> Div {
    div()
        .relative()
        .flex_shrink_0()
        .min_h_0()
        .w(app.desk.details_width())
        .child(inner)
        .child(edge(app.desk.details_drag.is_some(), cx))
}

/// Drag to size the panel, double-click for the default width.
fn edge(dragging: bool, cx: &Context<ProxyFilterApp>) -> Stateful<Div> {
    let line = cx.theme().primary;
    div()
        .id("details-edge")
        .group("details-edge")
        .absolute()
        .top_0()
        .bottom_0()
        .left(-GAP)
        .w(GAP)
        .flex()
        .justify_center()
        .items_center()
        .cursor_col_resize()
        // While the edge moves, the window must see the pointer over it too.
        .when(!dragging, |edge| edge.occlude())
        .tooltip(|window, cx| Tooltip::new(desk::resize_tip()).build(window, cx))
        .child(
            div()
                .w(px(2.))
                .h(relative(0.5))
                .rounded_full()
                .group_hover("details-edge", move |s| s.bg(line)),
        )
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, event: &MouseDownEvent, _, cx| {
                cx.stop_propagation();
                if event.click_count >= 2 {
                    this.desk.details_drag = None;
                    this.desk.details_width = None;
                    this.save_ui_prefs();
                } else {
                    this.desk.details_drag = Some((event.position.x, this.desk.details_width()));
                }
                cx.notify();
            }),
        )
}
