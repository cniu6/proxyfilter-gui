//! The one table every list page uses (connections, rules, proxies).
//!
//! Modelled on Argus's native tables: a quiet 32 px header whose labels sort
//! on click, flat 30 px rows without zebra or dividers, a 2 px accent rail on
//! the selected row, and a summary footer. Rows are virtualised with
//! `uniform_list`, so a list of thousands draws only what is on screen and
//! never needs paging. Callers describe columns once and reuse the same
//! slice for the header and every row, so headings always line up.
use crate::ui::tokens::{
    CAPTION, CARD_RADIUS, TABLE_CELL_PAD, TABLE_FOOTER_H, TABLE_HEADER_H, TABLE_MIN_H, TABLE_ROW_H,
    TABLE_TEXT,
};
use crate::ui::widgets::control::ControlExt;
use crate::ui::widgets::prose::prose;
use gpui_kit::component::{
    h_flex, scroll::ScrollableElement, theme::ActiveTheme, tooltip::Tooltip, v_flex, Icon,
    IconName, Sizable, StyledExt,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::ops::Range;

/// How wide a column is: a fixed width, or a share of what is left that
/// never shrinks below `min` logical pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Width {
    Fixed(f32),
    Grow { min: f32, weight: f32 },
}

/// Horizontal alignment of a column's header and cells.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Align {
    Start,
    End,
}

/// One column's geometry, shared by the header and every row.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Col {
    pub width: Width,
    pub align: Align,
}

impl Col {
    pub(crate) const fn fixed(width: f32) -> Self {
        Self {
            width: Width::Fixed(width),
            align: Align::Start,
        }
    }

    pub(crate) const fn grow(min: f32) -> Self {
        Self {
            width: Width::Grow { min, weight: 1. },
            align: Align::Start,
        }
    }

    pub(crate) const fn grow_by(min: f32, weight: f32) -> Self {
        Self {
            width: Width::Grow { min, weight },
            align: Align::Start,
        }
    }

    pub(crate) const fn end(mut self) -> Self {
        self.align = Align::End;
        self
    }
}

/// The table's outer frame. It fills the space its page gives it and keeps
/// at least `TABLE_MIN_H`, so the header, the virtual body and the footer
/// stay together on short windows.
pub(crate) fn frame(cx: &App) -> Div {
    let theme = cx.theme();
    v_flex()
        .relative()
        .flex_1()
        .min_h(TABLE_MIN_H)
        .min_w_0()
        .w_full()
        .overflow_hidden()
        .rounded(CARD_RADIUS)
        .bg(theme.secondary)
        .border_1()
        .border_color(theme.border)
}

/// A cell box with the column's width, padding and alignment. Text inside
/// is truncated rather than wrapped, so every row keeps the same height.
pub(crate) fn cell(col: Col) -> Div {
    let base = h_flex()
        .h_full()
        .min_w_0()
        .items_center()
        .overflow_hidden()
        .px(TABLE_CELL_PAD);
    let sized = match col.width {
        Width::Fixed(w) => base.w(px(w)).flex_shrink_0(),
        Width::Grow { min, weight } => base
            .flex_basis(px(0.))
            .flex_grow(weight)
            .flex_shrink(1.)
            .min_w(px(min)),
    };
    match col.align {
        Align::Start => sized.justify_start(),
        Align::End => sized.justify_end(),
    }
}

/// The header band: the same rail spacer as the rows, then one label per column.
pub(crate) fn header(cols: &[Col], labels: Vec<AnyElement>, cx: &App) -> Div {
    let theme = cx.theme();
    let mut band = h_flex()
        .flex_shrink_0()
        .w_full()
        .min_w_0()
        .h(TABLE_HEADER_H)
        .items_center()
        .border_b_1()
        .border_color(theme.border)
        .text_size(CAPTION)
        .text_color(theme.muted_foreground)
        .child(rail(false, theme.primary));
    for (col, label) in cols.iter().zip(labels) {
        band = band.child(cell(*col).child(label));
    }
    band
}

/// A plain, non-sorting header label.
pub(crate) fn label(text: impl Into<SharedString>) -> AnyElement {
    div()
        .min_w_0()
        .truncate()
        .child(text.into())
        .into_any_element()
}

/// A header label that sorts on click. Like Argus, only the active column
/// shows a chevron; idle columns brighten on hover to show they can sort.
pub(crate) fn sort_label(
    id: impl Into<ElementId>,
    text: impl Into<SharedString>,
    active: bool,
    desc: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme();
    let hover = theme.foreground;
    let text = text.into();
    h_flex()
        .id(id.into())
        .tab_index(0)
        .role(Role::Button)
        .aria_label(text.clone())
        .focus_visible(|s| s.border_1().border_color(theme.primary))
        .min_w_0()
        .items_center()
        .gap_1()
        .cursor_pointer()
        .when(active, |d| d.text_color(theme.foreground).font_medium())
        .hover(move |s| s.text_color(hover))
        .on_click(on_click)
        .child(div().min_w_0().truncate().child(text))
        .when(active, |d| {
            d.child(
                Icon::new(if desc {
                    IconName::ChevronDown
                } else {
                    IconName::ChevronUp
                })
                .xsmall()
                .text_color(theme.foreground),
            )
        })
        .into_any_element()
}

/// The 2 px accent rail on the leading edge; reserved on every row and the
/// header so the columns never shift when a row is selected.
pub(crate) fn rail(active: bool, accent: Hsla) -> Div {
    div()
        .w(px(2.))
        .h(px(18.))
        .flex_shrink_0()
        .rounded_full()
        .when(active, |d| d.bg(accent))
}

fn tint_alpha(selected: bool, hovered: bool) -> f32 {
    if selected {
        0.12
    } else if hovered {
        0.045
    } else {
        0.
    }
}

/// The parent row's stable ID scopes the transition, including in a virtual list.
#[derive(IntoElement)]
struct RowTint {
    selected: bool,
}

impl RenderOnce for RowTint {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        use gpui_kit::base::{transition, Transition};
        use std::time::Duration;
        let hover = window.use_keyed_state("row-hover", cx, |_, _| false);
        let hovered = *hover.read(cx);
        let tint = if self.selected {
            cx.theme().primary
        } else {
            cx.theme().foreground
        };
        let color = transition(
            "row-tint",
            tint.opacity(tint_alpha(self.selected, hovered)),
            Transition::new(Duration::from_millis(if hovered { 90 } else { 150 })),
            window,
            cx,
        );
        div()
            .id("row-hover-surface")
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .bg(color)
            .on_hover(move |inside, _, cx| hover.write(cx, *inside))
    }
}

/// Selection keeps its accent rail, independently of the pointer highlight.
pub(crate) fn row(id: impl Into<ElementId>, selected: bool, dim: bool, cx: &App) -> Stateful<Div> {
    let theme = cx.theme();
    let animate = crate::ui::animations_enabled() && !cx.reduce_motion();
    let hover_bg = theme.foreground.opacity(tint_alpha(false, true));
    h_flex()
        .id(id.into())
        .relative()
        .w_full()
        .min_w_0()
        .h(TABLE_ROW_H)
        .items_center()
        .text_size(TABLE_TEXT)
        .text_color(theme.foreground)
        .when(animate, |row| row.child(RowTint { selected }))
        .when(!animate && selected, |r| {
            r.bg(theme.primary.opacity(tint_alpha(true, false)))
        })
        .when(!animate && !selected, |r| r.hover(move |s| s.bg(hover_bg)))
        .when(dim, |r| r.text_color(theme.muted_foreground))
        .child(rail(selected, theme.primary))
}

/// The virtual body: only rows inside the viewport are built. `render`
/// receives the visible range with the owning view, so rows can use
/// `cx.listener` exactly like ordinary page elements.
pub(crate) fn body<V: 'static>(
    id: impl Into<ElementId>,
    count: usize,
    scroll: &UniformListScrollHandle,
    cx: &Context<V>,
    render: impl Fn(&mut V, Range<usize>, &mut Window, &mut Context<V>) -> Vec<AnyElement> + 'static,
) -> Div {
    div()
        .relative()
        .flex_1()
        .min_h_0()
        .w_full()
        .child(
            uniform_list(id, count, cx.processor(render))
                .track_scroll(scroll)
                .size_full()
                .py_1(),
        )
        .vertical_scrollbar(scroll)
}

/// The summary footer: counts on the left, a quiet hint on the right.
pub(crate) fn footer(
    left: impl Into<SharedString>,
    right: impl Into<SharedString>,
    cx: &App,
) -> Div {
    let theme = cx.theme();
    let right: SharedString = right.into();
    let full = right.clone();
    h_flex()
        .flex_shrink_0()
        .w_full()
        .min_w_0()
        .h(TABLE_FOOTER_H)
        .items_center()
        .justify_between()
        .gap_3()
        .px(TABLE_CELL_PAD + px(2.))
        .border_t_1()
        .border_color(theme.border)
        .text_size(CAPTION)
        .text_color(theme.muted_foreground)
        .child(div().min_w_0().truncate().child(left.into()))
        // The hint is the part a narrow window cuts off.
        .child(
            div()
                .id("table-footer-hint")
                .min_w_0()
                .truncate()
                .tooltip(move |window, cx| Tooltip::new(full.clone()).build(window, cx))
                .child(right),
        )
}

/// The empty state drawn inside the frame instead of the body.
pub(crate) fn empty(
    title: impl Into<SharedString>,
    detail: impl Into<SharedString>,
    action: Option<AnyElement>,
    cx: &App,
) -> Div {
    let theme = cx.theme();
    v_flex()
        .flex_1()
        .min_h_0()
        .items_center()
        .justify_center()
        .gap_1p5()
        .p_6()
        .child(
            Icon::new(IconName::Inbox)
                .with_size(px(28.))
                .text_color(theme.muted_foreground.opacity(0.6)),
        )
        .child(
            div()
                .text_size(TABLE_TEXT)
                .font_medium()
                .text_color(theme.foreground)
                .child(title.into()),
        )
        .child(
            div()
                .max_w(px(420.))
                .text_center()
                .text_size(CAPTION)
                .text_color(theme.muted_foreground)
                .child(prose(detail)),
        )
        .children(action.map(|a| div().pt_1().child(a)))
}

/// Muted secondary text inside a cell (PID, path, member list). Same size as
/// the row text so mixed cells share one baseline; colour carries the rank.
pub(crate) fn muted(text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .min_w_0()
        .truncate()
        .text_size(TABLE_TEXT)
        .text_color(cx.theme().muted_foreground)
        .child(text.into())
}

/// A small square icon button used for row actions (edit pen, probe, delete),
/// so every table offers the same affordance in the same place.
pub(crate) fn icon_action(
    id: impl Into<ElementId>,
    icon: impl Into<Icon>,
    tooltip: impl Into<SharedString>,
) -> gpui_kit::component::button::Button {
    use gpui_kit::component::button::{Button, ButtonVariants};
    let tooltip: SharedString = tooltip.into();
    Button::new(id)
        .ghost()
        .dense()
        .icon(icon)
        .tooltip(tooltip.clone())
        .accessibility_label(tooltip)
}

#[cfg(test)]
mod tests {
    #[test]
    fn leaving_a_row_removes_the_hover_tint_but_keeps_selection() {
        assert!(super::tint_alpha(false, true) > 0.);
        assert_eq!(super::tint_alpha(false, false), 0.);
        assert_eq!(
            super::tint_alpha(true, true),
            super::tint_alpha(true, false)
        );
        assert!(super::tint_alpha(true, false) > super::tint_alpha(false, true));
    }
}
