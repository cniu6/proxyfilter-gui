use crate::ui::tokens::{CARD_RADIUS, ROW_RADIUS, SUBCARD_RADIUS};
use gpui_kit::component::{
    h_flex, switch::Switch, tag::Tag, theme::ActiveTheme, v_flex, Sizable, StyledExt,
};
use gpui_kit::*;
use proxyfiter_core::ImplementationStage;
use proxyfiter_engine::EngineStatus;

/// Standard rounded card container used across all pages.
pub fn card(cx: &App) -> Div {
    let theme = cx.theme();
    v_flex()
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
                    .text_sm()
                    .font_bold()
                    .text_color(theme.foreground)
                    .child(title.into()),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(subtitle.into()),
            ),
    );
    if let Some(el) = right {
        row = row.child(el);
    }
    row
}

/// Unified KPI summary card.
pub fn kpi_card(
    title: impl Into<SharedString>,
    value: impl Into<SharedString>,
    sub: impl Into<SharedString>,
    accent: Hsla,
    cx: &App,
) -> Div {
    let theme = cx.theme();
    v_flex()
        .flex_1()
        .p_3()
        .rounded(CARD_RADIUS)
        .bg(theme.secondary)
        .border_1()
        .border_color(theme.border)
        .gap_1p5()
        .child(
            div()
                .text_xs()
                .font_medium()
                .text_color(theme.muted_foreground)
                .child(title.into()),
        )
        .child(
            div()
                .text_xl()
                .font_bold()
                .text_color(accent)
                .child(value.into()),
        )
        .child(
            div()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(sub.into()),
        )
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
    h_flex()
        .items_center()
        .justify_between()
        .gap_4()
        .py_1()
        .child(
            v_flex()
                .flex_1()
                .gap_0p5()
                .child(
                    div()
                        .text_xs()
                        .font_semibold()
                        .text_color(theme.foreground)
                        .child(title.into()),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(subtitle.into()),
                ),
        )
        .child(Switch::new(id).checked(checked).on_change(on_change))
}

/// Honest implementation-stage pill for engines and platform hooks.
pub fn stage_tag(stage: ImplementationStage) -> Tag {
    match stage {
        ImplementationStage::Real => Tag::success().small().child(stage.label()),
        ImplementationStage::Experimental => Tag::info().small().outline().child(stage.label()),
        ImplementationStage::PreRegisteredStub => {
            Tag::warning().small().outline().child(stage.label())
        }
    }
}

/// Honest runtime status pill for the active engine.
pub fn engine_status_tag(status: EngineStatus) -> Tag {
    match status {
        EngineStatus::Running => Tag::success().small().child("运行中"),
        EngineStatus::StubReady => Tag::warning().small().child("未实现"),
        EngineStatus::Degraded => Tag::danger().small().child("异常"),
        EngineStatus::Stopped => Tag::secondary().small().child("已停止"),
    }
}

/// Monospace-style recessed preview / log container.
pub fn mono_box(lines: Vec<String>, empty_hint: &str, cx: &App) -> Div {
    let theme = cx.theme();
    let mut box_div = v_flex()
        .p_3()
        .rounded(ROW_RADIUS)
        .bg(theme.background)
        .border_1()
        .border_color(theme.border.opacity(0.65))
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

/// Quiet secondary text for empty states, descriptions and supporting values.
pub fn hint(text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .text_xs()
        .text_color(cx.theme().muted_foreground)
        .child(text.into())
}
