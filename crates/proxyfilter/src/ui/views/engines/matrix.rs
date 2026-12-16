//! The guide under the mode list: the modes this system offers, best first,
//! with what each needs, then the no-injection alternatives researched for
//! this system that are not built yet.
use super::{descriptor, platform};
use crate::i18n::engines as tr;
use crate::ui::components::hint;
use crate::ui::palette;
use crate::ui::tokens::{self, BADGE_TEXT, CAPTION};
use crate::ui::ProxyFilterApp;
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::{h_flex, theme::ActiveTheme, v_flex, Icon, IconName, Sizable, StyledExt};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfilter_core::ImplementationStage;

pub(super) fn render(app: &ProxyFilterApp, cx: &App) -> Div {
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

    let mini_tag = |label: &'static str, color: Hsla| -> Div {
        div()
            .px_1p5()
            .py_0p5()
            .rounded_full()
            .border_1()
            .border_color(color.opacity(0.45))
            .bg(palette::status_tint(color, dark))
            .text_size(BADGE_TEXT)
            .font_medium()
            .text_color(color)
            .flex_shrink_0()
            .child(label)
    };

    struct LayerTier {
        code: String,
        title: &'static str,
        desc: Option<&'static str>,
        tone: Hsla,
        badges: Vec<(&'static str, Hsla)>,
    }

    let os = platform::HostOs::current();
    let mut offered: Vec<_> = app
        .descriptors
        .iter()
        .filter(|desc| platform::offered(desc.mode, os))
        .collect();
    offered.sort_by_key(|desc| platform::display_rank(desc.mode));
    let mut tiers: Vec<LayerTier> = offered
        .into_iter()
        .enumerate()
        .map(|(i, desc)| {
            let real = desc.stage == ImplementationStage::Real;
            let mut badges = Vec::new();
            if real && platform::recommended(desc.mode) {
                badges.push((tr::recommended_badge(), theme.success));
            }
            badges.push(if platform::opens_port(desc.mode) {
                (tr::port_badge(), theme.warning)
            } else {
                (tr::no_port_badge(), theme.info)
            });
            if !real {
                badges.push((tr::matrix_badge_reserved(), theme.muted_foreground));
            } else if desc.capabilities.requires_admin {
                badges.push((tr::matrix_badge_admin(), theme.warning));
            } else {
                badges.push((tr::matrix_badge_no_admin(), theme.success));
            }
            let tone = if !real {
                theme.muted_foreground
            } else if platform::recommended(desc.mode) {
                theme.success
            } else if platform::opens_port(desc.mode) {
                theme.warning
            } else {
                theme.info
            };
            LayerTier {
                code: if real {
                    format!("{}", i + 1)
                } else {
                    "—".into()
                },
                title: descriptor::title(desc.mode),
                desc: None,
                tone,
                badges,
            }
        })
        .collect();
    // Researched alternatives that need no injection, not built yet.
    let planned = platform::planned(os);
    let planned_from = tiers.len();
    tiers.extend(planned.into_iter().map(|(title, desc)| LayerTier {
        code: "+".into(),
        title,
        desc: Some(desc),
        tone: theme.muted_foreground,
        badges: vec![
            (tr::planned_badge(), theme.muted_foreground),
            (tr::no_port_badge(), theme.info),
        ],
    }));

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
        )
        .child(mini_tag(tr::matrix_axis_badge(), info_accent));

    let mut stack = v_flex().gap_0();
    let total = tiers.len();
    for (idx, tier) in tiers.into_iter().enumerate() {
        let LayerTier {
            code: tier_code,
            title,
            desc,
            tone,
            badges,
        } = tier;
        let is_last = idx + 1 == total;
        if idx == planned_from {
            stack = stack.child(
                div()
                    .pl(px(62.))
                    .pb_1()
                    .text_size(CAPTION)
                    .font_semibold()
                    .text_color(theme.muted_foreground)
                    .child(tr::matrix_planned(os.name())),
            );
        }
        let node_col = v_flex()
            .w(px(52.))
            .flex_shrink_0()
            .items_center()
            .child(
                div()
                    .w(px(48.))
                    .h(px(22.))
                    .rounded_full()
                    .bg(palette::status_tint(tone, dark))
                    .border_1()
                    .border_color(tone.opacity(0.55))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(BADGE_TEXT)
                    .font_semibold()
                    .text_color(tone)
                    .child(tier_code),
            )
            .when(!is_last, |col| {
                col.child(div().w(px(2.)).flex_1().min_h(px(14.)).bg(theme.border))
                    .child(
                        Icon::new(IconName::ChevronDown)
                            .with_size(px(11.))
                            .text_color(theme.muted_foreground.opacity(0.65)),
                    )
            });

        let detail_box =
            h_flex()
                .flex_1()
                .min_w_0()
                .rounded(tokens::ROW_RADIUS)
                .bg(step_bg)
                .border_1()
                .border_color(tone.opacity(0.28))
                .overflow_hidden()
                .mb(if is_last { px(0.) } else { px(8.) })
                .child(div().w(px(3.)).flex_shrink_0().bg(tone))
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
                                        .text_size(CAPTION)
                                        .font_semibold()
                                        .text_color(theme.foreground)
                                        .child(title),
                                )
                                .child(
                                    h_flex().items_center().gap_1().flex_wrap().children(
                                        badges.into_iter().map(|(lbl, c)| mini_tag(lbl, c)),
                                    ),
                                ),
                        )
                        .when_some(desc, |col, desc| col.child(hint(desc, cx))),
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
                .child(tr::matrix_tip()),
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
