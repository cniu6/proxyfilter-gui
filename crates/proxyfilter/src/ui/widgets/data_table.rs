//! Unified Data Table primitives shared across Routing Rules and Connections
//! so table containers, tinted column headers, 3px selection rails, row striping,
//! hover highlights and sortable column indicators stay 100% consistent globally.
use crate::ui::palette;
use crate::ui::tokens::{CAPTION, CARD_RADIUS, TABLE_HEADER_H};
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::{h_flex, theme::ActiveTheme, v_flex, Icon, IconName, Sizable, StyledExt};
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

/// Flush subtle footer bar anchored inside `table_card` for pagination or summary telemetry.
pub(crate) fn table_footer(cx: &App) -> Div {
    let theme = cx.theme();
    h_flex()
        .w_full()
        .min_w_0()
        .items_center()
        .justify_between()
        .flex_wrap()
        .gap_2()
        .px_3()
        .py_1p5()
        .bg(theme.muted.opacity(0.22))
        .border_t_1()
        .border_color(theme.border)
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

/// Interactive sortable header cell with active primary arrow or subtle idle sort indicator.
pub(crate) fn sort_header(
    id: &'static str,
    label: impl Into<SharedString>,
    active: bool,
    desc: bool,
    right_align: bool,
    on_click: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> Stateful<Div> {
    let theme = cx.theme().clone();
    let hover_bg = theme.muted.opacity(0.75);
    let hover_fg = theme.foreground;
    let icon_el = if active {
        Icon::new(if desc {
            IconName::ArrowDown
        } else {
            IconName::ArrowUp
        })
        .with_size(px(11.))
        .text_color(theme.primary)
        .into_any_element()
    } else {
        Icon::new(AssetIcon::ArrowUpDown)
            .with_size(px(10.))
            .text_color(theme.muted_foreground.opacity(0.55))
            .into_any_element()
    };

    h_flex()
        .id(id)
        .w_full()
        .min_w_0()
        .items_center()
        .gap_1()
        .px_1()
        .py_0p5()
        .rounded(px(4.))
        .when(right_align, |r| r.justify_end())
        .when(active, |r| r.text_color(theme.primary))
        .cursor_pointer()
        .hover(move |s| s.bg(hover_bg).text_color(hover_fg))
        .on_mouse_down(MouseButton::Left, on_click)
        .child(div().min_w_0().truncate().child(label.into()))
        .child(div().flex_shrink_0().child(icon_el))
}
