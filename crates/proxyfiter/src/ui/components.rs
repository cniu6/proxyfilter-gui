use crate::i18n::shell as tr;
use crate::ui::palette;
use crate::ui::tokens::{
    BODY, CAPTION, CARD_RADIUS, COMPACT_METRIC_SIZE, METRIC_SIZE, ROW_RADIUS, SUBCARD_RADIUS,
};
use crate::ui::typography;
use crate::ui::{widgets::segmented::segmented, ProxyFiterApp};
use gpui_kit::component::{
    h_flex, switch::Switch, tag::Tag, theme::ActiveTheme, v_flex, Icon, IconName, IconNamed,
    Sizable, StyledExt,
};
use gpui_kit::*;
use proxyfiter_core::ImplementationStage;
use proxyfiter_engine::EngineStatus;

/// Standard rounded frosted card container used across all pages.
pub fn card(cx: &App) -> Div {
    let theme = cx.theme();
    v_flex()
        .min_w_0()
        .p_3()
        .rounded(CARD_RADIUS)
        .bg(theme.secondary)
        .border_1()
        .border_color(theme.border)
        .gap_3()
}

/// Compact row card for rules, adapters, and processes.
pub fn subcard(cx: &App) -> Div {
    let theme = cx.theme();
    h_flex()
        .p_3()
        .rounded(SUBCARD_RADIUS)
        .bg(theme.secondary)
        .border_1()
        .border_color(theme.border)
        .items_center()
        .justify_between()
        .min_w_0()
        .gap_3()
}

/// Unified section header with title, muted subtitle, and optional right badge/action.
pub fn section_header(
    title: impl Into<SharedString>,
    subtitle: impl Into<SharedString>,
    right: Option<AnyElement>,
    cx: &App,
) -> Div {
    let theme = cx.theme();
    let mut row = h_flex().items_center().justify_between().gap_3().child(
        v_flex()
            .flex_1()
            .min_w_0()
            .gap_0p5()
            .child(
                div()
                    .text_size(BODY)
                    .font_semibold()
                    .text_color(theme.foreground)
                    .child(title.into()),
            )
            .child(hint(subtitle, cx)),
    );
    if let Some(el) = right {
        row = row.child(el);
    }
    row
}

/// One equal-width metric in a shared strip. The caption names the time range.
pub fn kpi_card(
    title: &'static str,
    value: String,
    sub: String,
    icon: IconName,
    compact: bool,
    cx: &App,
) -> Div {
    let size = if compact {
        COMPACT_METRIC_SIZE
    } else {
        METRIC_SIZE
    };
    v_flex()
        .flex_1()
        .min_w_0()
        .gap_1()
        .child(
            h_flex()
                .items_center()
                .gap_1p5()
                .text_size(CAPTION)
                .font_medium()
                .text_color(cx.theme().muted_foreground)
                .child(
                    Icon::new(icon)
                        .with_size(px(13.))
                        .text_color(cx.theme().primary),
                )
                .child(title),
        )
        .child(
            div()
                .font_family(typography::display_family())
                .text_size(size)
                .font_semibold()
                .text_color(cx.theme().foreground)
                .child(value),
        )
        .child(hint(sub, cx))
}

/// Separate columns inside a single panel without nesting bordered surfaces.
pub fn vertical_rule(cx: &App) -> Div {
    div().w(px(1.)).flex_shrink_0().bg(cx.theme().border)
}

/// Argus-style setting row with a leading 18 px icon beside the label and description.
pub fn setting_icon_row(
    icon: impl IconNamed,
    title: impl Into<SharedString>,
    detail: impl Into<SharedString>,
    control: impl IntoElement,
    cx: &App,
) -> Div {
    let theme = cx.theme();
    h_flex()
        .items_center()
        .justify_between()
        .flex_wrap()
        .gap_4()
        .py_1()
        .child(
            h_flex()
                .flex_1()
                .min_w(px(200.))
                .items_start()
                .gap_3()
                .child(
                    div().pt(px(2.)).flex_shrink_0().child(
                        Icon::new(icon)
                            .with_size(px(18.))
                            .text_color(theme.foreground),
                    ),
                )
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_0p5()
                        .child(
                            div()
                                .text_size(BODY)
                                .font_medium()
                                .text_color(theme.foreground)
                                .child(title.into()),
                        )
                        .child(hint(detail, cx)),
                ),
        )
        .child(div().flex_shrink_0().child(control))
}

/// Unified toggle setting row with title, explanation, and controlled `Switch`.
pub fn setting_switch_row<F>(
    id: impl Into<ElementId>,
    title: impl Into<SharedString>,
    subtitle: impl Into<SharedString>,
    checked: bool,
    on_change: F,
    cx: &App,
) -> Div
where
    F: Fn(&bool, &mut Window, &mut App) + 'static,
{
    let theme = cx.theme();
    let title: SharedString = title.into();
    h_flex()
        .items_center()
        .justify_between()
        .gap_4()
        .py_1()
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap_0p5()
                .child(
                    div()
                        .text_size(BODY)
                        .font_medium()
                        .text_color(theme.foreground)
                        .child(title.clone()),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(subtitle.into()),
                ),
        )
        .child(
            Switch::new(id)
                .accessibility_label(title)
                .checked(checked)
                .on_change(on_change),
        )
}

/// Toggle setting row with a leading 18 px icon matching Argus settings cards.
pub fn setting_icon_switch_row<F>(
    id: impl Into<ElementId>,
    icon: impl IconNamed,
    title: impl Into<SharedString>,
    subtitle: impl Into<SharedString>,
    checked: bool,
    on_change: F,
    cx: &App,
) -> Div
where
    F: Fn(&bool, &mut Window, &mut App) + 'static,
{
    let title: SharedString = title.into();
    setting_icon_row(
        icon,
        title.clone(),
        subtitle,
        Switch::new(id)
            .accessibility_label(title)
            .checked(checked)
            .on_change(on_change),
        cx,
    )
}

fn status_tag(text: &'static str, accent: Hsla, cx: &App) -> Tag {
    Tag::custom(
        accent.opacity(0.14),
        cx.theme().foreground,
        accent.opacity(0.60),
    )
    .small()
    .child(text)
}

/// Honest implementation-stage pill for engines and platform hooks.
pub fn stage_tag(stage: ImplementationStage, cx: &App) -> Tag {
    let theme = cx.theme();
    let (text, accent) = match stage {
        ImplementationStage::Real => (tr::available(), theme.success),
        ImplementationStage::Experimental => (tr::experimental(), theme.info),
        ImplementationStage::PreRegisteredStub => (tr::reserved(), theme.warning),
    };
    status_tag(text, accent, cx)
}

/// Honest runtime status pill for the active engine.
pub fn engine_status_tag(status: EngineStatus, cx: &App) -> Tag {
    let theme = cx.theme();
    let (label, accent) = match status {
        EngineStatus::Running => (tr::running(), theme.success),
        EngineStatus::StubReady => (tr::unavailable(), theme.warning),
        EngineStatus::Degraded => (tr::degraded(), theme.danger),
        EngineStatus::Stopped => (tr::stopped(), theme.muted_foreground),
    };
    status_tag(label, accent, cx)
}

/// Monospace-style recessed preview / log container.
pub fn mono_box(lines: Vec<String>, empty_hint: &str, cx: &App) -> Div {
    let theme = cx.theme();
    let mut box_div = v_flex()
        .p_3()
        .rounded(ROW_RADIUS)
        .bg(palette::track(cx))
        .border_1()
        .border_color(theme.border)
        .gap_0p5();
    if lines.is_empty() {
        box_div = box_div.child(
            div()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(empty_hint.to_string()),
        );
    } else {
        box_div = box_div.children(
            lines
                .into_iter()
                .map(|line| div().text_xs().text_color(theme.foreground).child(line)),
        );
    }
    box_div
}

/// A labelled segmented choice row. Every page uses this so the control,
/// height, radius and selected state stay identical.
pub fn choice_group<T, L>(
    id: &'static str,
    label: Option<SharedString>,
    options: &[(T, L)],
    selected: T,
    on_select: impl Fn(&mut ProxyFiterApp, T, &mut Window, &mut Context<ProxyFiterApp>)
        + Clone
        + 'static,
    cx: &Context<ProxyFiterApp>,
) -> Div
where
    T: Copy + PartialEq + 'static,
    L: Into<SharedString> + Clone + 'static,
{
    let mut column = v_flex().min_w_0().gap_1();
    if let Some(label) = label {
        column = column.child(div().text_xs().font_semibold().child(label));
    }
    column.child(segmented(id, options, selected, on_select, cx))
}

/// Quiet secondary text for empty states, descriptions and supporting values.
pub fn hint(text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .text_size(CAPTION)
        .text_color(cx.theme().muted_foreground)
        .child(text.into())
}
