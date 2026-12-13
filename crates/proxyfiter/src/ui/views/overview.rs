//! Session rates and cumulative payload totals have different time ranges.
mod usage;

use crate::format::{format_bps, format_bytes, format_duration_ns};
use crate::ui::components::{card, hint, kpi_card, section_header, vertical_rule};
use crate::ui::tokens::{CHART_HEIGHT, ROUTE_WIDTH, SUBCARD_RADIUS};
use crate::ui::{NavTab, ProxyFiterApp};
use gpui_kit::component::{
    button::Button, chart::AreaChart, h_flex, theme::ActiveTheme, v_flex, IconName, Sizable,
    StyledExt,
};
use gpui_kit::*;
use proxyfiter_core::{TelemetrySnapshot, ThroughputPoint};

/// Render the latest snapshot without sampling or changing the active engine.
pub fn render(app: &ProxyFiterApp, cx: &mut Context<ProxyFiterApp>) -> impl IntoElement {
    let snap = &app.snapshot;
    let chart = throughput(&snap.history, cx);
    let routes = usage::routes(snap, cx);
    let breakdown = if app.compact {
        card(cx)
            .child(chart)
            .child(routes.border_t_1().border_color(cx.theme().border).pt_3())
    } else {
        card(cx)
            .flex_row()
            .items_stretch()
            .gap_4()
            .p_4()
            .child(chart.flex_1().min_w_0())
            .child(vertical_rule(cx))
            .child(routes.w(ROUTE_WIDTH).flex_shrink_0())
    };
    v_flex()
        .gap_3()
        .child(metrics(snap, app.compact, cx))
        .child(breakdown)
        .child(usage::rankings(app, cx))
        .child(diagnostics(snap, cx))
}

fn metrics(snap: &TelemetrySnapshot, compact: bool, cx: &App) -> Div {
    // The sampler's default zero is not a measured idle interval yet.
    let rate = |bps| {
        if snap.history.is_empty() {
            "待采样".to_owned()
        } else {
            format_bps(bps)
        }
    };
    let panel = if compact {
        card(cx)
    } else {
        card(cx).p_4().gap_4()
    };
    panel
        .flex_row()
        .items_stretch()
        .child(kpi_card(
            "实时下行",
            rate(snap.current_down_bps),
            format!("累计下行 {}", format_bytes(snap.total_down_bytes)),
            IconName::ArrowDown,
            compact,
            cx,
        ))
        .child(vertical_rule(cx))
        .child(kpi_card(
            "实时上行",
            rate(snap.current_up_bps),
            format!("累计上行 {}", format_bytes(snap.total_up_bytes)),
            IconName::ArrowUp,
            compact,
            cx,
        ))
        .child(vertical_rule(cx))
        .child(kpi_card(
            "活跃连接",
            snap.active_connections.to_string(),
            format!("本次运行共 {} 条", snap.total_connections),
            IconName::Network,
            compact,
            cx,
        ))
}

fn waiting_for_data(points: &[ThroughputPoint]) -> Option<&'static str> {
    match points {
        [] => Some("等待首次采样"),
        [_] => Some("收到首个样本，等待下一次采样"),
        _ if points
            .iter()
            .all(|p| p.direct_kbps == 0. && p.proxy_kbps == 0.) =>
        {
            Some("采样期间没有转发流量")
        }
        _ => None,
    }
}

fn throughput(points: &[ThroughputPoint], cx: &Context<ProxyFiterApp>) -> Div {
    let theme = cx.theme();
    let legend = h_flex()
        .gap_3()
        .child(route_label("直连", theme.chart_1))
        .child(route_label("代理", theme.chart_2));
    let panel = v_flex().gap_3().child(section_header(
        "分流速率",
        format!("最近 {} 次采样 · 上下行合计", points.len()),
        Some(legend.into_any_element()),
        cx,
    ));
    if let Some(message) = waiting_for_data(points) {
        return panel.child(
            v_flex()
                .bg(theme.muted)
                .rounded(SUBCARD_RADIUS)
                .p_3()
                .gap_2()
                .items_start()
                .child(div().font_medium().child(message))
                .child(hint(
                    "确认监听已启动，再让客户端通过 HTTP CONNECT 或 SOCKS5 接入本机地址。",
                    cx,
                ))
                .child(
                    Button::new("overview-listener")
                        .small()
                        .outline()
                        .label("查看监听设置")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.navigate(NavTab::Engines);
                            cx.notify();
                        })),
                ),
        );
    }
    // Interpolate linearly. A smoothed curve can overshoot actual samples.
    panel.child(
        v_flex().h(CHART_HEIGHT).w_full().child(
            AreaChart::new(points.to_vec())
                .id("overview-throughput-chart")
                .appear(false)
                .x(|p| p.tick_label.clone())
                .x_tick_count(4)
                .y_axis(true)
                .y_tick_format(chart_rate)
                .y(|p| p.direct_kbps)
                .name("直连")
                .stroke(theme.chart_1)
                .fill(theme.chart_1.opacity(0.16))
                .linear()
                .y(|p| p.proxy_kbps)
                .name("代理")
                .stroke(theme.chart_2)
                .fill(theme.chart_2.opacity(0.12))
                .linear()
                .tooltip_value(|_, _, value| chart_rate(value).into()),
        ),
    )
}

fn route_label(label: &'static str, color: Hsla) -> Div {
    h_flex()
        .gap_1()
        .items_center()
        .text_xs()
        .child(div().size_2().rounded_full().bg(color))
        .child(label)
}

// Only the history is expressed in KiB/s. The shared formatter expects B/s.
fn chart_rate(kib_per_second: f64) -> String {
    let bytes = kib_per_second * 1024.;
    if bytes > 0. && bytes < 1. {
        "<1 B/s".to_owned()
    } else {
        format_bps(bytes.round() as u64)
    }
}

fn diagnostics(snap: &TelemetrySnapshot, cx: &App) -> Div {
    let memory = match snap.daemon_rss_kb {
        0 => "不可用".to_owned(),
        kib => format_bytes(kib.saturating_mul(1024)),
    };
    let latency = match snap.avg_rule_eval_ns {
        0 => "暂无数据".to_owned(),
        ns => format_duration_ns(ns),
    };
    h_flex()
        .flex_wrap()
        .gap_4()
        .child(hint(format!("进程驻留内存 {memory}"), cx))
        .child(hint(format!("平均规则匹配耗时 {latency}"), cx))
}

#[cfg(test)]
mod tests {
    use super::{chart_rate, waiting_for_data, ThroughputPoint};

    #[test]
    fn a_rate_chart_needs_two_samples_and_measured_traffic() {
        let mut points = vec![];
        assert_eq!(waiting_for_data(&points), Some("等待首次采样"));
        points.push(ThroughputPoint::default());
        assert!(waiting_for_data(&points).unwrap().contains("首个样本"));
        points.push(ThroughputPoint::default());
        assert_eq!(waiting_for_data(&points), Some("采样期间没有转发流量"));
        points[1].proxy_kbps = 0.01;
        assert_eq!(waiting_for_data(&points), None);
        points[1].proxy_kbps = 0.;
        points[0].direct_kbps = 1.;
        assert_eq!(waiting_for_data(&points), None);
    }

    #[test]
    fn chart_and_kpi_units_agree() {
        assert_eq!(chart_rate(0.), "0 B/s");
        assert_eq!(chart_rate(0.5), "512 B/s");
        assert_eq!(chart_rate(1.5), "1.5 KiB/s");
        assert_eq!(chart_rate(1536.), "1.5 MiB/s");
    }
}
