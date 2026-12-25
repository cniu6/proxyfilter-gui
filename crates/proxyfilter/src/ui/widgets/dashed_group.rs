//! Continuous dashed group outlines inside fixed-height `uniform_list` tables.
//!
//! Every row keeps the exact `TABLE_ROW_H` outer height so virtualization math
//! stays exact, while `pt`/`pb` on outer edges creates a crisp gap between
//! neighboring dashed boxes.

use crate::ui::tokens::{BADGE_TEXT, BODY, ROW_RADIUS, TABLE_CELL_PAD, TABLE_ROW_H};
use crate::ui::widgets::pill::{tag_pill, TagTone};
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::{h_flex, theme::ActiveTheme, Icon, Sizable, StyledExt};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

/// Position of a virtual-list row inside a dashed visual group box.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Edge {
    /// Standalone row without a group outline.
    None,
    /// First row of a multi-row group (top, left, right dashed border).
    First,
    /// Interior row of a group (left, right dashed border).
    Middle,
    /// Last row of a multi-row group (bottom, left, right dashed border).
    Last,
    /// Single-row group (all four sides dashed border).
    Only,
}

/// Horizontal inset shared by table headers and rows so columns align whether
/// or not a row sits inside a dashed group outline.
pub fn table_inset() -> Pixels {
    px(6.)
}

/// Start and end a table's footer on the same lines as the rows inside these
/// boxes, which sit further in than the footer's own padding.
pub fn align_footer(footer: Div) -> Div {
    footer
        .pl(TABLE_CELL_PAD + px(2.) + table_inset())
        .pr(TABLE_CELL_PAD + table_inset())
}

/// Wrap a table row element in its dashed group slice while keeping outer height
/// equal to `TABLE_ROW_H`.
pub fn wrap(edge: Edge, accent: Hsla, inner: impl IntoElement) -> Div {
    let outer = div()
        .w_full()
        .h(TABLE_ROW_H)
        .px(table_inset())
        .when(matches!(edge, Edge::First | Edge::Only), |d| d.pt(px(3.)))
        .when(matches!(edge, Edge::Last | Edge::Only), |d| d.pb(px(2.)));
    if edge == Edge::None {
        return outer.child(div().w_full().h_full().overflow_hidden().child(inner));
    }
    let border = accent.opacity(0.7);
    let box_el = div()
        .w_full()
        .h_full()
        .overflow_hidden()
        .border_dashed()
        .border_color(border)
        .when(edge == Edge::Only, |d| d.border_1().rounded(ROW_RADIUS))
        .when(edge == Edge::First, |d| {
            d.border_t_1()
                .border_l_1()
                .border_r_1()
                .rounded_t(ROW_RADIUS)
        })
        .when(edge == Edge::Middle, |d| d.border_l_1().border_r_1())
        .when(edge == Edge::Last, |d| {
            d.border_b_1()
                .border_l_1()
                .border_r_1()
                .rounded_b(ROW_RADIUS)
        })
        .child(inner);
    outer.child(box_el)
}

/// Background of a row that heads a box.
pub fn header_tint(accent: Hsla, cx: &App) -> Hsla {
    accent.opacity(if cx.theme().is_dark() { 0.10 } else { 0.06 })
}

/// The number of entries in a box, beside its title.
pub fn count_pill(count: usize, cx: &App) -> Div {
    tag_pill(count.to_string(), TagTone::Neutral, cx)
        .h(px(17.))
        .flex_shrink_0()
        .text_size(BADGE_TEXT)
}

/// Compact group header bar that shares `TABLE_ROW_H` with data rows.
pub fn header_row(
    id: impl Into<ElementId>,
    icon: AssetIcon,
    title: impl Into<SharedString>,
    count: usize,
    accent: Hsla,
    trailing: Option<AnyElement>,
    cx: &App,
) -> Stateful<Div> {
    let theme = cx.theme();
    h_flex()
        .id(id.into())
        .w_full()
        .h_full()
        .px_2p5()
        .gap_2()
        .items_center()
        .justify_between()
        .bg(header_tint(accent, cx))
        .child(
            h_flex()
                .min_w_0()
                .flex_1()
                .items_center()
                .gap_1p5()
                .child(
                    Icon::new(icon)
                        .with_size(px(13.))
                        .text_color(accent)
                        .flex_shrink_0(),
                )
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_size(BODY)
                        .font_medium()
                        .text_color(theme.foreground)
                        .child(title.into()),
                )
                .child(count_pill(count, cx)),
        )
        .when_some(trailing, |row, el| row.child(el))
}
