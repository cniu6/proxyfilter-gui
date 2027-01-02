//! Visual diagnostic overview strip for the live log: clickable severity
//! counters, a stacked local-clock activity timeline, top noisy processes,
//! and removable active-filter chips.
use super::level_name;
use crate::i18n::logs as tr;
use crate::ui::components::{card, hint};
use crate::ui::palette;
use crate::ui::tokens::{BADGE_TEXT, BODY, CAPTION, CONTROL_DENSE_H, SUBCARD_RADIUS};
use crate::ui::widgets::control::ControlExt;
use crate::ui::ProxyFilterApp;
use chrono::Local;
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex,
    theme::ActiveTheme,
    tooltip::Tooltip,
    v_flex, IconName, StyledExt,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfilter_core::mem_log::analysis::{ExtraFilters, LogSummary};
use proxyfilter_core::MemLogLevel;

fn short_clock(ms: u64) -> String {
    chrono::DateTime::from_timestamp_millis(ms as i64)
        .map(|dt| dt.with_timezone(&Local).format("%H:%M:%S").to_string())
        .unwrap_or_else(|| "00:00:00".to_owned())
}

pub(super) fn render(
    app: &ProxyFilterApp,
    summary: &LogSummary,
    filters: ExtraFilters<'_>,
    cx: &mut Context<ProxyFilterApp>,
) -> Div {
    let strip = level_strip(app, summary, cx);
    let body = if app.compact {
        v_flex()
            .gap_3()
            .child(timeline(summary, cx))
            .child(top_apps(app, summary, cx))
    } else {
        h_flex()
            .gap_3()
            .items_stretch()
            .child(timeline(summary, cx).flex_1().min_w_0())
            .child(top_apps(app, summary, cx).w(px(268.)).flex_shrink_0())
    };
    card(cx)
        .gap_3()
        .child(strip)
        .child(body)
        .when(!filters.is_empty(), |box_el| {
            box_el.child(filter_chips(app, filters, cx))
        })
}

/// Level filter, label, count, accent colour and footnote of one counter tile.
type StatTile = (
    Option<MemLogLevel>,
    &'static str,
    usize,
    Hsla,
    Option<String>,
);

fn level_strip(
    app: &ProxyFilterApp,
    summary: &LogSummary,
    cx: &mut Context<ProxyFilterApp>,
) -> Div {
    let theme = cx.theme();
    let total_note = (summary.folded_total > 0).then(|| tr::folded_total(summary.folded_total));
    let items: [StatTile; 4] = [
        (
            None,
            tr::stat_total(),
            summary.total_effective,
            theme.primary,
            total_note,
        ),
        (
            Some(MemLogLevel::Error),
            tr::stat_errors(),
            summary.error_effective,
            theme.danger,
            None,
        ),
        (
            Some(MemLogLevel::Warn),
            tr::stat_warns(),
            summary.warn_effective,
            theme.warning,
            None,
        ),
        (
            Some(MemLogLevel::Info),
            tr::stat_info(),
            summary.info_effective,
            theme.info,
            None,
        ),
    ];
    h_flex()
        .flex_wrap()
        .gap_2()
        .children(
            items
                .into_iter()
                .enumerate()
                .map(|(ix, (level, label, count, color, note))| {
                    let active = app.mem_log_level == level;
                    let track = palette::track(cx);
                    let border = if active { color } else { theme.border };
                    let bg = if active { color.opacity(0.14) } else { track };
                    let fg = theme.foreground;
                    let muted = theme.muted_foreground;
                    h_flex()
                        .id(("log-stat-tile", ix))
                        .flex_1()
                        .min_w(px(120.))
                        .h(px(46.))
                        .px_3()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .rounded(SUBCARD_RADIUS)
                        .border_1()
                        .border_color(border)
                        .bg(bg)
                        .cursor_pointer()
                        .hover(move |s| s.bg(color.opacity(0.10)))
                        .child(
                            h_flex()
                                .items_center()
                                .gap_1p5()
                                .min_w_0()
                                .child(div().w(px(6.)).h(px(6.)).rounded_full().bg(color))
                                .child(
                                    v_flex()
                                        .min_w_0()
                                        .child(
                                            div()
                                                .text_size(CAPTION)
                                                .text_color(if active { fg } else { muted })
                                                .truncate()
                                                .child(label),
                                        )
                                        .when_some(note, |col, text| {
                                            col.child(
                                                div()
                                                    .text_size(BADGE_TEXT)
                                                    .text_color(muted)
                                                    .truncate()
                                                    .child(text),
                                            )
                                        }),
                                ),
                        )
                        .child(
                            div()
                                .text_size(px(18.))
                                .font_semibold()
                                .text_color(if count > 0 && level.is_some() {
                                    color
                                } else {
                                    fg
                                })
                                .child(count.to_string()),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.mem_log_level = if level.is_some() && this.mem_log_level == level {
                                None
                            } else {
                                level
                            };
                            this.log_pick.clear();
                            cx.notify();
                        }))
                }),
        )
}

fn timeline(summary: &LogSummary, cx: &App) -> Div {
    let theme = cx.theme();
    let max_total = summary
        .buckets
        .iter()
        .map(|b| b.total())
        .max()
        .unwrap_or(1)
        .max(1) as f32;
    let bar_h = 56.0f32;
    let bars = summary.buckets.iter().enumerate().map(|(ix, b)| {
        let total = b.total();
        let err_h = if b.error > 0 {
            ((b.error as f32 / max_total) * bar_h).max(3.0)
        } else {
            0.0
        };
        let warn_h = if b.warn > 0 {
            ((b.warn as f32 / max_total) * bar_h).max(3.0)
        } else {
            0.0
        };
        let info_h = if b.info > 0 {
            ((b.info as f32 / max_total) * bar_h).max(3.0)
        } else {
            0.0
        };
        let tip = tr::timeline_bucket(
            short_clock(b.start_ms),
            short_clock(b.end_ms),
            total,
            b.error,
            b.warn,
            b.folded,
        );
        v_flex()
            .id(("log-bucket", ix))
            .flex_1()
            .min_w(px(4.))
            .h(px(bar_h))
            .justify_end()
            .rounded(px(2.))
            .bg(if total == 0 {
                theme.border.opacity(0.28)
            } else {
                theme.border.opacity(0.10)
            })
            .overflow_hidden()
            .hover(|s| s.bg(theme.primary.opacity(0.12)))
            .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
            .when(info_h > 0.0, |col| {
                col.child(div().w_full().h(px(info_h)).bg(theme.info.opacity(0.85)))
            })
            .when(warn_h > 0.0, |col| {
                col.child(div().w_full().h(px(warn_h)).bg(theme.warning.opacity(0.90)))
            })
            .when(err_h > 0.0, |col| {
                col.child(div().w_full().h(px(err_h)).bg(theme.danger.opacity(0.95)))
            })
    });
    v_flex()
        .gap_2()
        .p_2p5()
        .rounded(SUBCARD_RADIUS)
        .bg(palette::track(cx))
        .border_1()
        .border_color(theme.border)
        .child(
            h_flex()
                .justify_between()
                .items_center()
                .child(
                    div()
                        .text_size(CAPTION)
                        .font_medium()
                        .text_color(theme.foreground)
                        .child(tr::timeline_title()),
                )
                .child(
                    div()
                        .text_size(BADGE_TEXT)
                        .text_color(theme.muted_foreground)
                        .child(format!(
                            "{} – {}",
                            short_clock(summary.min_ms),
                            short_clock(summary.max_ms)
                        )),
                ),
        )
        .child(h_flex().w_full().items_end().gap(px(3.)).children(bars))
}

fn top_apps(app: &ProxyFilterApp, summary: &LogSummary, cx: &mut Context<ProxyFilterApp>) -> Div {
    let theme = cx.theme();
    let max_eff = summary.top_apps.first().map_or(1, |a| a.effective.max(1)) as f32;
    let rows = summary
        .top_apps
        .iter()
        .take(4)
        .enumerate()
        .map(|(ix, stat)| {
            let name = stat.app.clone();
            let active = app
                .mem_log_app_filter
                .as_deref()
                .is_some_and(|sel| sel.eq_ignore_ascii_case(&stat.app));
            let eff = stat.effective.max(1) as f32;
            let fill_pct = (eff / max_eff).clamp(0.06, 1.0);
            let err_share = stat.error as f32 / eff;
            let warn_share = stat.warn as f32 / eff;
            let info_share = (1.0 - err_share - warn_share).max(0.0);
            let border = if active {
                theme.primary
            } else {
                theme.border.opacity(0.0)
            };
            let fg = theme.foreground;
            let muted = theme.muted_foreground;
            let (danger, warning, info) = (theme.danger, theme.warning, theme.info);
            v_flex()
                .id(("log-app-bar", ix))
                .gap_0p5()
                .px_1p5()
                .py_0p5()
                .rounded(px(4.))
                .border_1()
                .border_color(border)
                .cursor_pointer()
                .hover(|s| s.bg(theme.primary.opacity(0.08)))
                .child(
                    h_flex()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .truncate()
                                .text_size(CAPTION)
                                .font_medium()
                                .text_color(fg)
                                .child(stat.app.clone()),
                        )
                        .child(
                            div()
                                .text_size(BADGE_TEXT)
                                .text_color(muted)
                                .flex_shrink_0()
                                .child(stat.effective.to_string()),
                        ),
                )
                .child(
                    div()
                        .w_full()
                        .h(px(4.))
                        .rounded_full()
                        .bg(theme.border.opacity(0.35))
                        .overflow_hidden()
                        .child(
                            h_flex()
                                .w(relative(fill_pct))
                                .h_full()
                                .when(stat.error > 0, |r| {
                                    r.child(div().w(relative(err_share)).h_full().bg(danger))
                                })
                                .when(stat.warn > 0, |r| {
                                    r.child(div().w(relative(warn_share)).h_full().bg(warning))
                                })
                                .when(stat.info > 0, |r| {
                                    r.child(div().w(relative(info_share)).h_full().bg(info))
                                }),
                        ),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    if this
                        .mem_log_app_filter
                        .as_deref()
                        .is_some_and(|sel| sel.eq_ignore_ascii_case(&name))
                    {
                        this.mem_log_app_filter = None;
                    } else {
                        this.mem_log_app_filter = Some(name.clone());
                    }
                    this.log_pick.clear();
                    cx.notify();
                }))
        });
    v_flex()
        .gap_1p5()
        .p_2p5()
        .rounded(SUBCARD_RADIUS)
        .bg(palette::track(cx))
        .border_1()
        .border_color(theme.border)
        .child(
            div()
                .text_size(CAPTION)
                .font_medium()
                .text_color(theme.foreground)
                .child(tr::top_apps_title()),
        )
        .when(summary.top_apps.is_empty(), |col| {
            col.child(hint(tr::no_apps(), cx))
        })
        .children(rows)
}

fn filter_chips(
    _app: &ProxyFilterApp,
    filters: ExtraFilters<'_>,
    cx: &mut Context<ProxyFilterApp>,
) -> Div {
    let mut chips: Vec<AnyElement> = Vec::new();
    let chip = |id: &'static str,
                text: String,
                on_clear: Box<dyn Fn(&mut ProxyFilterApp)>,
                cx: &mut Context<ProxyFilterApp>| {
        let theme = cx.theme();
        h_flex()
            .id(id)
            .h(CONTROL_DENSE_H)
            .px_2()
            .items_center()
            .gap_1()
            .rounded(px(4.))
            .bg(theme.primary.opacity(0.12))
            .border_1()
            .border_color(theme.primary.opacity(0.4))
            .text_size(CAPTION)
            .text_color(theme.foreground)
            .cursor_pointer()
            .child(div().max_w(px(260.)).truncate().child(text))
            .child(
                gpui_kit::component::Icon::new(IconName::Close)
                    .size(px(12.))
                    .text_color(theme.muted_foreground),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                on_clear(this);
                this.log_pick.clear();
                cx.notify();
            }))
            .into_any_element()
    };
    if let Some(level) = filters.level {
        chips.push(chip(
            "log-chip-level",
            tr::filter_level(level_name(level)),
            Box::new(|this| this.mem_log_level = None),
            cx,
        ));
    }
    if let Some(app_name) = filters.app {
        chips.push(chip(
            "log-chip-app",
            tr::filter_app(app_name),
            Box::new(|this| this.mem_log_app_filter = None),
            cx,
        ));
    }
    if let Some(key) = filters.group_key {
        let label = key.split_once(':').map_or(key, |(_, rest)| rest);
        chips.push(chip(
            "log-chip-group",
            tr::filter_group(label),
            Box::new(|this| this.mem_log_group_key = None),
            cx,
        ));
    }
    h_flex()
        .flex_wrap()
        .items_center()
        .gap_2()
        .children(chips)
        .child(
            Button::new("log-clear-extra-filters")
                .ghost()
                .text_label(tr::clear_filters())
                .on_click(cx.listener(|this, _, _, cx| {
                    this.mem_log_level = None;
                    this.mem_log_app_filter = None;
                    this.mem_log_group_key = None;
                    this.log_pick.clear();
                    cx.notify();
                })),
        )
        .text_size(BODY)
}
