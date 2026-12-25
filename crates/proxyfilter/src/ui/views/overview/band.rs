//! The vital figures as one strip: download, upload, connections and rule
//! matching side by side, each a large light number over its last minutes.
//! The overview opens with it and the connection list can carry it on top.
//! Pointing at a cell reads its curve: the time and the value at that time.
use crate::format::{format_bps, format_bytes, format_duration_ns};
use crate::i18n::{desk, overview as tr};
use crate::ui::palette;
use crate::ui::tokens::{BADGE_TEXT, BAND_H, CAPTION, CARD_RADIUS, FIGURE_SIZE};
use crate::ui::typography;
use crate::ui::widgets::sparkline::{sample_at, sparkline};
use crate::ui::ProxyFilterApp;
use gpui_kit::component::{h_flex, theme::ActiveTheme, v_flex, StyledExt};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfilter_core::{TelemetrySnapshot, ThroughputPoint};
use std::rc::Rc;

struct Cell {
    id: &'static str,
    title: String,
    value: String,
    sub: String,
    /// What the curve shows: the highest value of the period, or the share
    /// that went through a proxy.
    ceiling: String,
    color: Hsla,
    series: Vec<f64>,
    /// Whether a hairline separates it from the cell on its left.
    rule: bool,
}

const NARROW_H: Pixels = px(104.);
/// Narrower than this, four cells side by side cut their captions off, so the
/// strip becomes two rows of two.
const TWO_ROWS_BELOW: Pixels = px(660.);
const TWO_ROWS_CELL_H: Pixels = px(90.);
const NARROW_FIGURE: Pixels = px(24.);

pub(in crate::ui) fn render(app: &ProxyFilterApp, cx: &mut Context<ProxyFilterApp>) -> Div {
    let snap = &app.snapshot;
    let narrow = app.compact;
    let len = snap.history.len();
    let two_rows = app.content_w < TWO_ROWS_BELOW;
    let cells: Vec<AnyElement> = cells(snap, cx)
        .into_iter()
        .enumerate()
        .map(|(ix, mut spec)| {
            let hover = app
                .band_hover
                .filter(|&(cell, slot)| cell == ix && slot < len)
                .map(|(_, slot)| slot);
            if let Some(slot) = hover {
                let point = &snap.history[slot];
                let value = readout(ix, point);
                // A narrow cell has no room for both on one line.
                if narrow {
                    spec.title = point.tick_label.clone();
                    spec.sub = value;
                } else {
                    spec.sub = format!("{} · {value}", point.tick_label);
                }
            }
            let bounds = app.band_bounds[ix].clone();
            // The first cell of each row has no rule on its left.
            spec.rule = ix > 0 && !(two_rows && ix == 2);
            let cell = cell(spec, ix, hover, bounds, len, narrow, cx);
            if !two_rows {
                return cell;
            }
            div()
                .w(relative(0.5))
                .h(TWO_ROWS_CELL_H)
                .flex()
                .when(ix >= 2, |c| c.border_t_1())
                .border_color(cx.theme().border)
                .child(cell)
                .into_any_element()
        })
        .collect();
    let theme = cx.theme();
    h_flex()
        .flex_shrink_0()
        .w_full()
        .map(|band| match (two_rows, narrow) {
            (true, _) => band.flex_wrap().h(TWO_ROWS_CELL_H * 2. + px(2.)),
            (false, true) => band.h(NARROW_H),
            (false, false) => band.h(BAND_H),
        })
        .items_stretch()
        .overflow_hidden()
        .rounded(CARD_RADIUS)
        .bg(theme.secondary)
        .border_1()
        .border_color(theme.border)
        .children(cells)
}

/// What the curve of cell `ix` showed at one sample.
fn readout(ix: usize, point: &ThroughputPoint) -> String {
    match ix {
        0 => super::chart_rate(point.down_kbps),
        1 => super::chart_rate(point.up_kbps),
        2 => format!("{} {}", desk::sb_active(), point.active_connections),
        _ => {
            let sum = point.direct_kbps + point.proxy_kbps;
            if sum > 0.0 {
                desk::proxied((point.proxy_kbps / sum * 100.0).round() as u64)
            } else {
                "—".to_owned()
            }
        }
    }
}

/// `12.4 MiB/s` as a figure and its unit.
fn split_unit(value: &str) -> (&str, &str) {
    value
        .split_once(' ')
        .filter(|(number, _)| number.starts_with(|c: char| c.is_ascii_digit()))
        .unwrap_or((value, ""))
}

fn cell(
    spec: Cell,
    ix: usize,
    hover: Option<usize>,
    bounds: Rc<std::cell::Cell<Bounds<Pixels>>>,
    len: usize,
    narrow: bool,
    cx: &mut Context<ProxyFilterApp>,
) -> AnyElement {
    let on_move = {
        let bounds = bounds.clone();
        cx.listener(
            move |this: &mut ProxyFilterApp, ev: &MouseMoveEvent, _, cx| {
                let at = sample_at(bounds.get(), ev.position.x, len).map(|slot| (ix, slot));
                if this.band_hover != at {
                    this.band_hover = at;
                    cx.notify();
                }
            },
        )
    };
    let on_leave = cx.listener(move |this: &mut ProxyFilterApp, inside: &bool, _, cx| {
        if !*inside && this.band_hover.is_some_and(|(cell, _)| cell == ix) {
            this.band_hover = None;
            cx.notify();
        }
    });
    let theme = cx.theme();
    let (figure, unit) = split_unit(&spec.value);
    // Words such as "sampling" are no figure and would not fit at its size.
    let worded = !figure.starts_with(|c: char| c.is_ascii_digit());
    let size = match (worded, narrow) {
        (true, _) => px(18.),
        (_, true) if figure.len() > 4 => px(20.),
        (_, true) => NARROW_FIGURE,
        _ => FIGURE_SIZE,
    };
    div()
        .relative()
        .flex_1()
        .min_w_0()
        .h_full()
        .overflow_hidden()
        .when(spec.rule, |c| c.border_l_1().border_color(theme.border))
        // The curve lies behind the figures, along the bottom.
        .child(
            div()
                .absolute()
                .left_0()
                .right_0()
                .bottom_0()
                .opacity(0.75)
                .child(sparkline(
                    spec.series,
                    spec.color,
                    if narrow { px(30.) } else { px(42.) },
                    hover,
                    bounds,
                )),
        )
        .child(
            v_flex()
                .id(spec.id)
                .on_mouse_move(on_move)
                .on_hover(on_leave)
                .role(Role::Label)
                // AccessKit exposes static text through Value, including the UIA name.
                .aria_value(format!("{} · {} · {}", spec.title, spec.value, spec.sub))
                .relative()
                .size_full()
                .px_3p5()
                .pt_2p5()
                .child(
                    h_flex()
                        .items_center()
                        .gap_1p5()
                        .text_size(CAPTION)
                        .child(
                            div()
                                .size(px(7.))
                                .flex_shrink_0()
                                .rounded_full()
                                .bg(spec.color),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_color(theme.muted_foreground)
                                .child(spec.title),
                        )
                        .when(!narrow && !spec.ceiling.is_empty(), |row| {
                            row.child(
                                div()
                                    .flex_shrink_0()
                                    .text_size(BADGE_TEXT)
                                    .text_color(theme.muted_foreground.opacity(0.85))
                                    .child(spec.ceiling),
                            )
                        }),
                )
                .child(
                    h_flex()
                        .items_baseline()
                        .gap_1()
                        .min_w_0()
                        .pt_0p5()
                        .child(
                            div()
                                .font_family(typography::display_family())
                                .text_size(size)
                                .font_light()
                                .line_height(relative(1.2))
                                .when(worded, |figure| figure.min_w_0().truncate())
                                .when(!worded, |figure| figure.flex_shrink_0().whitespace_nowrap())
                                .child(figure.to_owned()),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_size(CAPTION)
                                .text_color(theme.muted_foreground)
                                .child(unit.to_owned()),
                        ),
                )
                .child(
                    div()
                        .truncate()
                        .text_size(CAPTION)
                        .text_color(if hover.is_some() {
                            theme.foreground
                        } else {
                            theme.muted_foreground
                        })
                        .child(spec.sub),
                ),
        )
        .into_any_element()
}

fn cells(snap: &TelemetrySnapshot, cx: &App) -> [Cell; 4] {
    let mc = palette::metric_colors(cx);
    // Split cumulative up/down proportional samples across history, plus throughput curves.
    let total_bytes = snap.total_down_bytes.saturating_add(snap.total_up_bytes);
    let proxy_bytes = snap.proxy_down_bytes.saturating_add(snap.proxy_up_bytes);
    let share_pct = if total_bytes > 0 {
        ((proxy_bytes as f64 / total_bytes as f64) * 100.0).round() as u64
    } else {
        0
    };
    let rate = |bps| {
        if snap.history.is_empty() {
            tr::sampling().to_owned()
        } else {
            format_bps(bps)
        }
    };
    let down_series: Vec<f64> = snap.history.iter().map(|p| p.down_kbps).collect();
    let up_series: Vec<f64> = snap.history.iter().map(|p| p.up_kbps).collect();
    let active_series: Vec<f64> = snap
        .history
        .iter()
        .map(|p| p.active_connections as f64)
        .collect();
    let ratio_series: Vec<f64> = snap
        .history
        .iter()
        .map(|p| {
            let sum = p.direct_kbps + p.proxy_kbps;
            if sum > 0.0 {
                (p.proxy_kbps / sum) * 100.0
            } else {
                0.0
            }
        })
        .collect();

    let peak_down = down_series.iter().copied().fold(0.0_f64, f64::max);
    let peak_up = up_series.iter().copied().fold(0.0_f64, f64::max);
    let peak_active = snap
        .history
        .iter()
        .map(|p| p.active_connections)
        .max()
        .unwrap_or(0)
        .max(snap.active_connections as u64);
    let rate_ceiling = |peak: f64| {
        if peak > 0.0 {
            desk::peak(super::chart_rate(peak))
        } else {
            String::new()
        }
    };

    let eval_value = if snap.avg_rule_eval_ns == 0 {
        format!("{share_pct}%")
    } else {
        format_duration_ns(snap.avg_rule_eval_ns)
    };
    let eval_title = if snap.avg_rule_eval_ns == 0 {
        tr::proxy_share()
    } else {
        tr::rule_eval_kpi()
    };
    let eval_sub = if snap.blocked_connections > 0 {
        tr::rule_eval_blocked(snap.blocked_connections)
    } else {
        tr::proxy_share_sub(format_bytes(proxy_bytes), format_bytes(total_bytes))
    };

    [
        Cell {
            id: "overview-download",
            title: tr::download().to_owned(),
            value: rate(snap.current_down_bps),
            sub: tr::total_down(format_bytes(snap.total_down_bytes)),
            ceiling: rate_ceiling(peak_down),
            color: mc.down,
            rule: false,
            series: down_series,
        },
        Cell {
            id: "overview-upload",
            title: tr::upload().to_owned(),
            value: rate(snap.current_up_bps),
            sub: tr::total_up(format_bytes(snap.total_up_bytes)),
            ceiling: rate_ceiling(peak_up),
            color: mc.up,
            rule: false,
            series: up_series,
        },
        Cell {
            id: "overview-active",
            title: tr::active().to_owned(),
            value: snap.active_connections.to_string(),
            sub: tr::active_tcp_udp(
                snap.active_tcp_connections,
                snap.active_udp_connections,
                snap.total_connections,
            ),
            ceiling: if peak_active > 0 {
                desk::peak(peak_active)
            } else {
                String::new()
            },
            color: mc.active,
            rule: false,
            series: active_series,
        },
        Cell {
            id: "overview-share",
            title: eval_title.to_owned(),
            value: eval_value,
            sub: eval_sub,
            ceiling: if share_pct > 0 && snap.avg_rule_eval_ns > 0 {
                desk::proxied(share_pct)
            } else {
                String::new()
            },
            color: mc.eval,
            rule: false,
            series: ratio_series,
        },
    ]
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_a_figure_is_split_from_its_unit() {
        use super::split_unit;
        assert_eq!(split_unit("12.4 MiB/s"), ("12.4", "MiB/s"));
        assert_eq!(split_unit("38%"), ("38%", ""));
        assert_eq!(split_unit("no data yet"), ("no data yet", ""));
    }
}
