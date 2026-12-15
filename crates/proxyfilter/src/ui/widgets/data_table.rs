//! Unified Data Table primitives shared across Routing Rules and Connections
//! so table containers, tinted column headers, 3px selection rails, row striping,
//! hover highlights and sortable column indicators stay 100% consistent globally.
use crate::ui::palette;
use crate::ui::tokens::{CAPTION, CARD_RADIUS, TABLE_HEADER_H};
use gpui_kit::component::{h_flex, theme::ActiveTheme, v_flex, StyledExt};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

/// Frosted rounded table container matching `components::card` chrome but flush-padded
/// so header strips, dividers and zebra rows span edge-to-edge cleanly.
pub(crate) fn table_card(cx: &App) -> Div {
    let theme = cx.theme();
    v_flex()
        .relative()
        .overflow_hidden()
        .min_w_0()
        .w_full()
        .rounded(CARD_RADIUS)
        .bg(theme.secondary)
        .border_1()
        .border_color(theme.border)
        .gap_0()
        .child(
            div()
                .absolute()
                .top_0()
                .left_0()
                .right_0()
                .h(px(1.))
                .bg(palette::card_top_sheen(cx)),
        )
}

/// Flush tinted header strip aligned to every data row's `px_3` horizontal inset and `3px` rail.
pub(crate) fn table_header(cx: &App) -> Div {
    let theme = cx.theme();
    h_flex()
        .w_full()
        .min_w_0()
        .h(TABLE_HEADER_H)
        .items_center()
        .gap_2()
        .px_3()
        .bg(theme.muted.opacity(0.32))
        .border_b_1()
        .border_color(theme.border)
        .text_size(CAPTION)
        .font_semibold()
        .text_color(theme.muted_foreground)
        .child(rail_spacer())
}

/// 3px left rail spacer reserved in headers so column edges never shift relative to rows.
pub(crate) fn rail_spacer() -> Div {
    div().w(px(3.)).flex_shrink_0()
}

/// 3px vertical accent/selection rail at the leading edge of a table row.
pub(crate) fn row_rail(active: bool, accent: Hsla) -> Div {
    div()
        .w(px(3.))
        .h_full()
        .rounded_full()
        .flex_shrink_0()
        .when(active, |rail| rail.bg(accent))
}

/// Subtle zebra row background tint shared across Classic tables.
pub(crate) fn zebra_bg(cx: &App) -> Hsla {
    cx.theme().muted.opacity(0.24)
}
