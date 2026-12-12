use crate::format::{format_bps, format_bytes};
use crate::ui::ProxyFiterApp;
use crate::ui::components::{card, kpi_card, section_header, stage_tag};
use crate::ui::tokens::{CHART_HEIGHT, RIGHT_RANK_WIDTH};
use gpui_kit::component::{
    Sizable, StyledExt,
    button::{Button, ButtonVariants},
    chart::AreaChart,
    h_flex,
    progress::Progress,
    tag::Tag,
    theme::ActiveTheme,
    v_flex,
};
use gpui_kit::*;
use proxyfiter_core::ThroughputPoint;
use std::sync::atomic::Ordering;

pub fn render(app: &ProxyFiterApp, cx: &mut Context<ProxyFiterApp>) -> impl IntoElement {
    let theme = cx.theme();
    let snap = &app.snapshot;
    let active_engine = app.core.config.read().active_engine;
    let rss_mb = snap.daemon_rss_kb as f64 / 1024.0;
    let demo_on = app.core.demo_traffic_enabled.load(Ordering::Relaxed);

    let chart_data: Vec<ThroughputPoint> = snap.history.clone();
    let max_app_bytes = snap
        .app_summaries
        .iter()
        .map(|a| a.up_bytes + a.down_bytes)
        .max()
        .unwrap_or(1)
        .max(1);

    let kpi_row = h_flex()
        .gap_3()
        .child(kpi_card(
            "实时下行速率",
            format_bps(snap.current_down_bps),
            format!("累计下行 {}", format_bytes(snap.total_down_bytes)),
            theme.chart_1,
            cx,
        ))
        .child(kpi_card(
            "实时上行速率",
            format_bps(snap.current_up_bps),
            format!("累计上行 {}", format_bytes(snap.total_up_bytes)),
            theme.chart_2,
            cx,
        ))
        .child(kpi_card(
            "活跃 / 累计连接",
            format!("{} / {}", snap.active_connections, snap.total_connections),
            if demo_on {
                "当前包含演示预览流".to_string()
            } else {
                format!("仅统计真实流量 ({})", app.core.config.read().mixed_listen_addr)
            },
            theme.info,
            cx,
        ))
        .child(kpi_card(
            "进程物理内存 (实测)",
            format!("{rss_mb:.1} MB"),
            format!(
                "匹配 {} ns · 已防环 {} 次",
                snap.avg_rule_eval_ns,
                app.core.loop_guard.prevented_loops()
            ),
            theme.success,
            cx,
        ));

    let chart_card = card(cx)
        .flex_1()
        .child(section_header(
            "60 秒实时分流吞吐趋势 (KB/s)",
            if demo_on {
                "当前为演示预览波动（可在右上角切回纯真实流量）"
            } else {
                "当前为 100% 真实转发采集（可通过 HTTP/SOCKS5 代理端口触发实时曲线）"
            },
            Some(
                h_flex()
                    .gap_2()
                    .child(Tag::primary().small().child("代理下行"))
                    .child(Tag::success().small().child("直连下行"))
                    .into_any_element(),
            ),
            cx,
        ))
        .child(
            div().h(CHART_HEIGHT).w_full().child(
                AreaChart::new(chart_data)
                    .id("overview-throughput-chart")
                    .x(|p| p.tick_label.clone())
                    .y(|p| p.proxy_kbps)
                    .stroke(theme.chart_1)
                    .fill(theme.chart_1.opacity(0.24))
                    .natural()
                    .y(|p| p.direct_kbps)
                    .stroke(theme.chart_2)
                    .fill(theme.chart_2.opacity(0.18))
                    .natural()
                    .tick_margin(8),
            ),
        );

    let rank_card = card(cx)
        .w(RIGHT_RANK_WIDTH)
        .child(section_header(
            "应用流量排行 (内存汇总)",
            "30s 异步原子落盘",
            None,
            cx,
        ))
        .children(snap.app_summaries.iter().take(5).enumerate().map(|(idx, item)| {
            let total = item.up_bytes + item.down_bytes;
            let pct = ((total as f32 / max_app_bytes as f32) * 100.0).clamp(5.0, 100.0);
            v_flex()
                .gap_1()
                .child(
                    h_flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_xs()
                                .font_medium()
                                .text_color(theme.foreground)
                                .child(item.process_name.clone()),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(format_bytes(total)),
                        ),
                )
                .child(Progress::new(("app-bar", idx)).value(pct).small())
                .child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(format!("{} · {} 连接", item.primary_action, item.total_conns)),
                )
        }));

    let engine_switcher = card(cx)
        .child(section_header(
            "同一规则核心下的 8 种模式切换",
            "绿色=已实装真实转发 · 蓝色=实验阶段 · 橙色=已预留架构接口（待接入驱动/内核）",
            None,
            cx,
        ))
        .child(h_flex().flex_wrap().gap_2().children(
            app.descriptors.iter().enumerate().map(|(idx, desc)| {
                let mode = desc.mode;
                let active = active_engine == mode;
                let btn = Button::new(("quick-eng", idx))
                    .small()
                    .label(mode.label())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.switch_engine(mode);
                        cx.notify();
                    }));
                h_flex()
                    .gap_1()
                    .items_center()
                    .child(if active { btn.primary() } else { btn.outline() })
                    .child(stage_tag(desc.stage))
            }),
        ));

    v_flex()
        .gap_4()
        .child(kpi_row)
        .child(h_flex().gap_4().child(chart_card).child(rank_card))
        .child(engine_switcher)
}
