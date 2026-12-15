//! Stop, PAC consent and rebind require a second step. Reserved engines stay read-only.
mod commands;
mod descriptor;
#[cfg(test)]
mod localization;
mod state;

use self::{
    commands::{click, Event},
    state::{Action, View},
};
use crate::i18n::{common, engines as tr, shell as shell_tr};
use crate::ui::tokens::{BADGE_TEXT, CAPTION};
use crate::ui::{
    components::{card, hint, section_header, setting_icon_switch_row, stage_tag},
    mode_label, palette, tokens,
    widgets::{data_table, pill::semantic_badge},
    ProxyFilterApp,
};
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex,
    theme::ActiveTheme,
    v_flex, Icon, IconName, Sizable, StyledExt,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfilter_core::{EngineMode, ImplementationStage};
pub(in crate::ui) use state::Review;

/// Application layer (top) -> system hook / virtual NIC -> lowest kernel driver (bottom).
fn layer_rank(mode: EngineMode) -> u8 {
    match mode {
        EngineMode::MixedInbound => 1,
        EngineMode::SystemProxyPac => 2,
        EngineMode::WinsockHook => 3,
        EngineMode::DirectNic => 4,
        EngineMode::Tun => 5,
        EngineMode::WfpCalloutRedirect => 6,
        EngineMode::WfpFirewall => 7,
        EngineMode::WinDivert => 8,
    }
}

fn layer_label(mode: EngineMode) -> &'static str {
    match mode {
        EngineMode::MixedInbound => tr::layer_l7(),
        EngineMode::SystemProxyPac => tr::layer_pac(),
        EngineMode::WinsockHook => tr::layer_hook(),
        EngineMode::DirectNic => tr::layer_nic(),
        EngineMode::Tun => tr::layer_tun(),
        EngineMode::WfpCalloutRedirect => tr::layer_wfp_redirect(),
        EngineMode::WfpFirewall => tr::layer_wfp_fw(),
        EngineMode::WinDivert => tr::layer_kernel(),
    }
}

/// Every control observes one committed selection and the current live status.
pub(crate) fn render(app: &ProxyFilterApp, cx: &mut Context<ProxyFilterApp>) -> Div {
    let (frame, mode, granted, address, auto_start) = {
        let cfg = app.core.config.read();
        (
            app.frame(),
            cfg.active_engine,
            cfg.manual_pac_enabled,
            cfg.mixed_listen_addr.clone(),
            cfg.auto_start_listener,
        )
    };
    let view = View {
        frame,
        mode,
        granted,
        status: app.core.engine_status(),
    };
    let mut ordered: Vec<_> = app.descriptors.iter().collect();
    ordered.sort_by_key(|desc| layer_rank(desc.mode));

    let theme = cx.theme().clone();
    let list = ordered.into_iter().enumerate().map(|(i, desc)| {
        let selected = view.mode == desc.mode;
        let stackable = matches!(
            desc.mode,
            EngineMode::MixedInbound | EngineMode::SystemProxyPac
        );
        let hover_bg = theme.secondary_hover;
        let mut row = h_flex()
            .w_full()
            .min_w_0()
            .items_center()
            .justify_between()
            .gap_2p5()
            .px_3()
            .py_2()
            .when(i > 0, |r| r.border_t_1().border_color(theme.border))
            .when(selected, |r| r.bg(theme.sidebar_accent))
            .when(!selected && i % 2 == 1, |r| r.bg(data_table::zebra_bg(cx)))
            .when(!selected, |r| r.hover(move |s| s.bg(hover_bg)))
            .child(data_table::row_rail(selected, theme.primary))
            .child(
                v_flex()
                    .gap_0p5()
                    .min_w_0()
                    .flex_1()
                    .child(
                        h_flex()
                            .gap_1p5()
                            .items_center()
                            .flex_wrap()
                            .child(
                                div()
                                    .text_size(tokens::TABLE_TEXT)
                                    .font_semibold()
                                    .text_color(theme.foreground)
                                    .child(descriptor::title(desc.mode)),
                            )
                            .child(semantic_badge(
                                layer_label(desc.mode),
                                theme.muted_foreground,
                                cx,
                            ))
                            .when(stackable, |r| {
                                r.child(semantic_badge(tr::concurrent_badge(), theme.info, cx))
                            })
                            .child(stage_tag(desc.stage, cx))
                            .when(selected, |row| row.child(hint(tr::selected(), cx))),
                    )
                    .child(hint(descriptor::description(desc), cx)),
            );
        if desc.stage == ImplementationStage::Real && (!selected || view.needs_consent()) {
            let (label, action) = match desc.mode {
                EngineMode::MixedInbound => (tr::use_mixed(), Action::Mixed),
                EngineMode::SystemProxyPac => (tr::enable_pac(), Action::Pac),
                _ => return row,
            };
            row = row.child(
                Button::new(("activate", i))
                    .xsmall()
                    .outline()
                    .label(label)
                    .on_click(click(view, Event::Select(action), cx)),
            );
        }
        row
    });
    let engines_table = data_table::table_card(cx)
        .child(
            data_table::table_header(cx)
                .child(div().flex_1().min_w_0().child(shell_tr::engines()))
                .child(
                    div()
                        .flex_shrink_0()
                        .text_size(tokens::CAPTION)
                        .font_normal()
                        .child(tr::matrix_axis_badge()),
                ),
        )
        .children(list);
    v_flex()
        .gap_2p5()
        .child(listener(app, view, &address, auto_start, cx))
        .child(engines_table)
        .child(hierarchy_matrix(cx))
}

fn hierarchy_matrix(cx: &App) -> Div {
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
        code: &'static str,
        title: &'static str,
        desc: &'static str,
        tone: Hsla,
        badges: Vec<(&'static str, Hsla)>,
    }

    let tiers = [
        LayerTier {
            code: "L1",
            title: tr::matrix_row_l7(),
            desc: tr::matrix_desc_l7(),
            tone: theme.success,
            badges: vec![
                (tr::matrix_badge_no_admin(), theme.success),
                (tr::matrix_badge_stackable(), theme.info),
            ],
        },
        LayerTier {
            code: "L2",
            title: tr::matrix_row_pac(),
            desc: tr::matrix_desc_pac(),
            tone: theme.success,
            badges: vec![
                (tr::matrix_badge_no_admin(), theme.success),
                (tr::matrix_badge_stackable(), theme.info),
            ],
        },
        LayerTier {
            code: "L3–L4",
            title: tr::matrix_row_hook(),
            desc: tr::matrix_desc_hook(),
            tone: theme.info,
            badges: vec![
                (tr::matrix_badge_usermode(), theme.info),
                (tr::matrix_badge_reserved(), theme.muted_foreground),
            ],
        },
        LayerTier {
            code: "L5",
            title: tr::matrix_row_tun(),
            desc: tr::matrix_desc_tun(),
            tone: theme.chart_1,
            badges: vec![
                (tr::matrix_badge_admin(), theme.warning),
                (tr::matrix_badge_reserved(), theme.muted_foreground),
            ],
        },
        LayerTier {
            code: "L6–L8",
            title: tr::matrix_row_kernel(),
            desc: tr::matrix_desc_kernel(),
            tone: theme.warning,
            badges: vec![
                (tr::matrix_badge_kernel(), theme.warning),
                (tr::matrix_badge_reserved(), theme.muted_foreground),
            ],
        },
    ];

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
                                .child(tr::matrix_title()),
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
                        .child(hint(desc, cx)),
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

fn listener(
    app: &ProxyFilterApp,
    view: View,
    address: &str,
    auto_start: bool,
    cx: &Context<ProxyFilterApp>,
) -> Div {
    let control = view.control().filter(|_| {
        app.descriptors
            .iter()
            .any(|d| d.mode == view.mode && d.stage == ImplementationStage::Real)
    });
    let status_button = control.map(|action| {
        let is_stop = action == Action::Stop;
        let btn = Button::new("engine-control")
            .small()
            .label(if is_stop { tr::stop() } else { tr::start() })
            .on_click(click(view, Event::Select(action), cx));
        if is_stop {
            btn.outline().into_any_element()
        } else {
            btn.primary().into_any_element()
        }
    });
    let panel = card(cx)
        .child(section_header(
            tr::listener(mode_label(view.mode), address),
            if view.needs_consent() {
                tr::needs_consent()
            } else {
                tr::manual_setup()
            },
            status_button,
            cx,
        ))
        .child(
            h_flex()
                .when(app.compact, |row| row.flex_col().items_stretch())
                .when(!app.compact, |row| row.items_end())
                .gap_2()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(app.listener.render(tr::endpoint(), cx)),
                )
                .child(
                    h_flex()
                        .gap_1p5()
                        .flex_shrink_0()
                        .child(
                            Button::new("revert-listener")
                                .small()
                                .outline()
                                .label(tr::discard())
                                .on_click(click(view, Event::Revert, cx)),
                        )
                        .child(
                            Button::new("check-listener")
                                .small()
                                .outline()
                                .label(tr::review())
                                .on_click(click(view, Event::Check, cx)),
                        ),
                ),
        )
        .when_some(app.listener_failure, |panel, reason| {
            let label = tr::previous_failure(reason.text(), reason.code());
            panel.child(hint(label, cx).text_color(cx.theme().danger))
        })
        .child(div().h(px(1.)).bg(cx.theme().border))
        .child(setting_icon_switch_row(
            "engines-auto-start",
            AssetIcon::Power,
            tr::auto_start_title(),
            tr::auto_start_summary(),
            auto_start,
            cx.listener(|app, next: &bool, window, cx| {
                let enabled = *next;
                app.change_config(
                    tr::saved(),
                    window,
                    cx,
                    move |cfg| cfg.auto_start_listener = enabled,
                    |_, _, _, _| {},
                );
                cx.notify();
            }),
            cx,
        ))
        .child(div().h(px(1.)).bg(cx.theme().border))
        .child(hint(tr::concurrency_note(), cx));
    panel.child(super::pac::render(app, cx))
}

pub(super) fn review_warning(review: &Review) -> Option<String> {
    review.action.warning()
}

pub(super) fn cancel_listener(
    review: &Review,
    cx: &Context<ProxyFilterApp>,
) -> impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static {
    let weak = cx.weak_entity();
    let frame = review.source.frame;
    move |_, _, cx| {
        let _ = weak.update(cx, |app, cx| {
            let _ = frame;
            app.gate.invalidate();
            app.confirm = None;
            app.message(tr::cancelled());
            cx.notify();
        });
    }
}

pub(super) fn confirm_modal_actions(
    review: &Review,
    cx: &Context<ProxyFilterApp>,
) -> (&'static str, bool, Div) {
    let view = review.source;
    let (title, danger) = match &review.action {
        Action::Stop => (tr::stop(), true),
        Action::Pac => (tr::enable_pac(), false),
        Action::Rebind(_) => (tr::review(), false),
        Action::Start => (tr::start(), false),
        Action::Mixed => (tr::use_mixed(), false),
    };
    let buttons = h_flex()
        .justify_end()
        .gap_2()
        .items_center()
        .child(
            Button::new("cancel-engine")
                .small()
                .outline()
                .label(common::cancel())
                .on_click(click(view, Event::Cancel, cx)),
        )
        .child({
            let btn = Button::new("confirm-engine")
                .small()
                .label(tr::confirm_action())
                .on_click(click(view, Event::Confirm(review.clone()), cx));
            if danger {
                btn.danger()
            } else {
                btn.primary()
            }
        });
    (title, danger, buttons)
}
