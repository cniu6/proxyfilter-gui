//! The guide under the mode list: the same modes in the same order, shallowest
//! first, with what each does, when to use it and what it needs.
use super::{descriptor, platform, state::View};
use crate::i18n::engines as tr;
use crate::ui::components::hint;
use crate::ui::palette;
use crate::ui::tokens::{self, BADGE_TEXT, CAPTION};
use crate::ui::widgets::pill::semantic_badge;
use crate::ui::widgets::prose::prose;
use crate::ui::ProxyFilterApp;
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::{h_flex, theme::ActiveTheme, v_flex, Icon, IconName, Sizable, StyledExt};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfilter_core::ImplementationStage;
use proxyfilter_engine::EngineDescriptor;

/// The colour that tells a mode's standing: recommended, port, or neither.
fn tone(desc: &EngineDescriptor, cx: &App) -> Hsla {
    let theme = cx.theme();
    if !desc.stage.runnable() {
        theme.muted_foreground
    } else if platform::recommended(desc.mode) {
        theme.success
    } else if platform::opens_port(desc.mode) {
        theme.warning
    } else {
        theme.info
    }
}

/// The numbered pill both lists share; `index` counts from the shallowest.
pub(super) fn step(index: usize, desc: &EngineDescriptor, cx: &App) -> Div {
    let theme = cx.theme();
    let tone = tone(desc, cx);
    div()
        .w(px(32.))
        .h(px(20.))
        .flex_shrink_0()
        .rounded_full()
        .bg(palette::status_tint(tone, theme.is_dark()))
        .border_1()
        .border_color(tone.opacity(0.55))
        .flex()
        .items_center()
        .justify_center()
        .text_size(BADGE_TEXT)
        .font_semibold()
        .text_color(tone)
        .child(format!("{}", index + 1))
}

pub(super) fn render(app: &ProxyFilterApp, view: View, cx: &App) -> Div {
    let theme = cx.theme().clone();
    let dark = theme.is_dark();
    let info_accent = theme.info;
    let frame_bg = info_accent.opacity(if dark { 0.075 } else { 0.045 });
    let frame_border = info_accent.opacity(if dark { 0.42 } else { 0.34 });
    let step_bg = if dark {
        theme.background.opacity(0.48)
    } else {
        theme.background.opacity(0.84)
    };

    let os = platform::HostOs::current();
    let listed = super::listed(app, view);
    let total = listed.len();
    let header = h_flex()
        .items_center()
        .justify_between()
        .flex_wrap()
        .gap_2()
        .child(
            h_flex()
                .items_center()
                .gap_2p5()
                .min_w_0()
                .flex_1()
                .child(
                    div()
                        .w(px(30.))
                        .h(px(30.))
                        .rounded_full()
                        .bg(info_accent.opacity(if dark { 0.22 } else { 0.14 }))
                        .border_1()
                        .border_color(info_accent.opacity(0.45))
                        .flex()
                        .items_center()
                        .justify_center()
                        .flex_shrink_0()
                        .child(
                            Icon::new(IconName::Info)
                                .with_size(px(15.))
                                .text_color(info_accent),
                        ),
                )
                .child(
                    v_flex()
                        .min_w_0()
                        .flex_1()
                        .gap_0p5()
                        .child(
                            div()
                                .text_size(tokens::SECTION_TITLE)
                                .font_semibold()
                                .text_color(theme.foreground)
                                .child(tr::matrix_title(os.name())),
                        )
                        .child(hint(tr::matrix_subtitle(), cx)),
                ),
        );

    let mut stack = v_flex().gap_0();
    for (idx, desc) in listed.into_iter().enumerate() {
        let is_last = idx + 1 == total;
        let tone = tone(desc, cx);
        let mut badges = Vec::new();
        if desc.stage.runnable() && platform::recommended(desc.mode) {
            badges.push((tr::recommended_badge(), theme.success));
        }
        if platform::opens_port(desc.mode) {
            badges.push((tr::port_badge(), theme.warning));
        }
        if desc.stage == ImplementationStage::Experimental {
            badges.push((tr::matrix_badge_experimental(), theme.info));
        }
        if !desc.stage.runnable() {
            badges.push((tr::matrix_badge_reserved(), theme.muted_foreground));
        } else if desc.capabilities.requires_admin {
            badges.push((tr::matrix_badge_admin(), theme.warning));
        } else {
            badges.push((tr::matrix_badge_no_admin(), theme.success));
        }
        // The line and chevron lead down to the next, deeper layer.
        let node_col = v_flex()
            .w(px(32.))
            .flex_shrink_0()
            .items_center()
            .pt_2()
            .child(step(idx, desc, cx))
            .when(!is_last, |col| {
                col.child(div().w(px(2.)).flex_1().min_h(px(14.)).bg(theme.border))
                    .child(
                        Icon::new(IconName::ChevronDown)
                            .with_size(px(11.))
                            .text_color(theme.muted_foreground.opacity(0.65)),
                    )
            });

        let detail_box = h_flex()
            .flex_1()
            .min_w_0()
            .rounded(tokens::ROW_RADIUS)
            .bg(step_bg)
            .border_1()
            .border_color(tone.opacity(0.28))
            .overflow_hidden()
            .mb(if is_last { px(0.) } else { px(8.) })
            .child(div().w(px(3.)).h_full().flex_shrink_0().bg(tone))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .px_3()
                    .py_2()
                    .gap_1()
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap_1p5()
                            .child(
                                div()
                                    .text_size(tokens::BODY)
                                    .font_semibold()
                                    .text_color(theme.foreground)
                                    .child(descriptor::title(desc.mode)),
                            )
                            .child(
                                h_flex().items_center().gap_1().flex_wrap().children(
                                    badges
                                        .into_iter()
                                        .map(|(label, color)| semantic_badge(label, color, cx)),
                                ),
                            ),
                    )
                    .child(hint(descriptor::description(desc), cx))
                    .child(hint(platform::usage(desc.mode), cx).text_color(theme.foreground)),
            );

        stack = stack.child(
            h_flex()
                .w_full()
                .items_stretch()
                .gap_2p5()
                .child(node_col)
                .child(detail_box),
        );
    }

    let tip_bar = h_flex()
        .items_center()
        .gap_2()
        .px_3()
        .py_2()
        .rounded(tokens::ROW_RADIUS)
        .bg(info_accent.opacity(if dark { 0.14 } else { 0.10 }))
        .border_1()
        .border_color(info_accent.opacity(0.32))
        .child(
            Icon::new(AssetIcon::ShieldCheck)
                .with_size(px(14.))
                .text_color(info_accent),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_size(CAPTION)
                .font_medium()
                .text_color(theme.foreground)
                .child(prose(tr::matrix_tip())),
        );

    // Independent framed info callout container (distinct from standard engine cards).
    h_flex()
        .mt_2()
        .w_full()
        .min_w_0()
        .rounded(tokens::CARD_RADIUS)
        .bg(frame_bg)
        .border_1()
        .border_color(frame_border)
        .overflow_hidden()
        .child(div().w(px(4.)).flex_shrink_0().bg(info_accent))
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .p_3()
                .gap_2p5()
                .child(header)
                .child(div().h(px(1.)).w_full().bg(info_accent.opacity(0.22)))
                .child(stack)
                .child(tip_bar),
        )
}
