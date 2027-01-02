//! Grouped-by-signature error view with proportional volume bars, folded
//! counts, route context badges, top apps, and one-click drill-down.
use super::level_name;
use crate::i18n::logs as tr;
use crate::ui::components::{card, hint};
use crate::ui::palette;
use crate::ui::tokens::{BADGE_TEXT, BODY, CAPTION, SUBCARD_RADIUS};
use crate::ui::widgets::control::ControlExt;
use crate::ui::ProxyFilterApp;
use chrono::Local;
use gpui_kit::component::{
    button::Button, h_flex, scroll::ScrollableElement, theme::ActiveTheme, tooltip::Tooltip,
    v_flex, StyledExt,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfilter_core::mem_log::analysis::ErrorGroup;
use proxyfilter_core::MemLogLevel;

fn short_clock(ms: u64) -> String {
    chrono::DateTime::from_timestamp_millis(ms as i64)
        .map(|dt| dt.with_timezone(&Local).format("%H:%M:%S").to_string())
        .unwrap_or_else(|| "00:00:00".to_owned())
}

pub(super) fn render(groups: &[ErrorGroup], cx: &mut Context<ProxyFilterApp>) -> Div {
    let max_eff = groups.first().map_or(1, |g| g.effective_count.max(1)) as f32;
    let rows: Vec<AnyElement> = groups
        .iter()
        .enumerate()
        .map(|(ix, group)| row(ix, group, max_eff, cx))
        .collect();
    card(cx)
        .p_2()
        .gap_2()
        .child(
            h_flex()
                .px_1()
                .justify_between()
                .items_center()
                .gap_2()
                .child(hint(tr::group_hint(), cx))
                .child(
                    div()
                        .text_size(CAPTION)
                        .text_color(cx.theme().muted_foreground)
                        .flex_shrink_0()
                        .child(tr::group_count(groups.len())),
                ),
        )
        .child(
            div()
                .id("mem-log-groups-scroll")
                .relative()
                .w_full()
                .h(px(420.))
                .rounded(SUBCARD_RADIUS)
                .bg(palette::track(cx))
                .overflow_y_scrollbar()
                .child(v_flex().w_full().p_2().gap_1p5().children(rows)),
        )
}

fn row(
    ix: usize,
    group: &ErrorGroup,
    max_eff: f32,
    cx: &mut Context<ProxyFilterApp>,
) -> AnyElement {
    let theme = cx.theme();
    let color = match group.level {
        MemLogLevel::Info => theme.info,
        MemLogLevel::Warn => theme.warning,
        MemLogLevel::Error => theme.danger,
    };
    let ratio = (group.effective_count as f32 / max_eff).clamp(0.04, 1.0);
    let key = group.group_key.clone();
    let key_btn = key.clone();
    let apps_text = group
        .top_apps
        .iter()
        .map(|(name, count)| format!("{name} ×{count}"))
        .collect::<Vec<_>>()
        .join(" · ");
    let span = if group.first_ms == group.last_ms {
        short_clock(group.last_ms)
    } else {
        format!(
            "{} – {}",
            short_clock(group.first_ms),
            short_clock(group.last_ms)
        )
    };
    let sample_tip = group.sample_clean_msg.clone();
    let route_badges: Vec<AnyElement> = group
        .routes
        .iter()
        .take(3)
        .map(|(route, _)| {
            div()
                .px_1p5()
                .py_0p5()
                .rounded(px(4.))
                .bg(theme.primary.opacity(0.12))
                .text_size(BADGE_TEXT)
                .text_color(theme.primary)
                .flex_shrink_0()
                .child(*route)
                .into_any_element()
        })
        .collect();
    let card_bg = theme.secondary;
    let border = theme.border;
    let fg = theme.foreground;
    let muted = theme.muted_foreground;
    v_flex()
        .id(("log-group-row", ix))
        .w_full()
        .gap_1p5()
        .p_2p5()
        .rounded(SUBCARD_RADIUS)
        .bg(card_bg)
        .border_1()
        .border_color(border)
        .cursor_pointer()
        .hover(|s| s.border_color(color.opacity(0.6)))
        .child(
            h_flex()
                .w_full()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    h_flex()
                        .min_w_0()
                        .flex_1()
                        .items_center()
                        .gap_1p5()
                        .child(
                            div()
                                .px_1p5()
                                .py_0p5()
                                .rounded(px(4.))
                                .bg(color.opacity(0.16))
                                .text_size(BADGE_TEXT)
                                .font_semibold()
                                .text_color(color)
                                .flex_shrink_0()
                                .child(level_name(group.level)),
                        )
                        .children(route_badges)
                        .child(
                            div()
                                .id(("log-group-sig", ix))
                                .min_w_0()
                                .flex_1()
                                .truncate()
                                .text_size(BODY)
                                .font_medium()
                                .text_color(fg)
                                .tooltip(move |window, cx| {
                                    Tooltip::new(sample_tip.clone()).build(window, cx)
                                })
                                .child(group.signature.clone()),
                        ),
                )
                .child(
                    h_flex()
                        .items_center()
                        .gap_2()
                        .flex_shrink_0()
                        .when(group.folded > 0, |r| {
                            r.child(
                                div()
                                    .px_1p5()
                                    .py_0p5()
                                    .rounded(px(4.))
                                    .bg(theme.warning.opacity(0.14))
                                    .text_size(BADGE_TEXT)
                                    .text_color(theme.warning)
                                    .child(tr::folded_badge(group.folded)),
                            )
                        })
                        .child(
                            div()
                                .text_size(BODY)
                                .font_semibold()
                                .text_color(color)
                                .child(format!("×{}", group.effective_count)),
                        )
                        .child(
                            Button::new(("log-group-drill", ix))
                                .dense()
                                .text_label(tr::filter_this())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.mem_log_group_key = Some(key_btn.clone());
                                    this.mem_log_grouped = false;
                                    this.log_pick.clear();
                                    cx.notify();
                                })),
                        ),
                ),
        )
        .child(
            div()
                .w_full()
                .h(px(4.))
                .rounded_full()
                .bg(border.opacity(0.35))
                .overflow_hidden()
                .child(
                    div()
                        .w(relative(ratio))
                        .h_full()
                        .rounded_full()
                        .bg(color.opacity(0.8)),
                ),
        )
        .child(
            h_flex()
                .w_full()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .truncate()
                        .text_size(CAPTION)
                        .text_color(muted)
                        .child(apps_text),
                )
                .child(
                    div()
                        .text_size(BADGE_TEXT)
                        .text_color(muted)
                        .flex_shrink_0()
                        .child(span),
                ),
        )
        .on_click(cx.listener(move |this, _, _, cx| {
            this.mem_log_group_key = Some(key.clone());
            this.mem_log_grouped = false;
            this.log_pick.clear();
            cx.notify();
        }))
        .into_any_element()
}
