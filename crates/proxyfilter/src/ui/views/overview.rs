//! Session rates in one band, the rate chart, and cumulative route breakdowns.
use crate::ui::widgets::prose::prose;
pub(in crate::ui) mod band;
mod featured;
pub(in crate::ui) mod topology;
mod usage;

use crate::format::format_bps;
use crate::i18n::{common, overview as tr};
use crate::ui::components::{card, hint, section_header, vertical_rule};
use crate::ui::palette;
use crate::ui::tokens::{BODY, CAPTION, CHART_HEIGHT, ROUTE_WIDTH, SUBCARD_RADIUS};
use crate::ui::widgets::control::ControlExt;
use crate::ui::{NavTab, ProxyFilterApp};
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::{
    button::Button, h_flex, theme::ActiveTheme, v_flex, Icon, Sizable, StyledExt,
};
use gpui_kit::*;
use proxyfilter_core::ThroughputPoint;

/// Render the latest snapshot without sampling or changing the active engine.
pub fn render(app: &ProxyFilterApp, cx: &mut Context<ProxyFilterApp>) -> impl IntoElement {
    let snap = &app.snapshot;
    let chart = throughput(app, &snap.history, cx);
    let routes = usage::routes(snap, cx);
    let breakdown = if app.compact {
        card(cx)
            .child(chart)
            .child(routes.border_t_1().border_color(cx.theme().border).pt_2p5())
    } else {
        card(cx)
            .flex_row()
            .items_stretch()
            .gap_3()
            .p_3()
            .child(chart.flex_1().min_w_0())
            .child(vertical_rule(cx))
            .child(routes.w(ROUTE_WIDTH).flex_shrink_0())
    };
    v_flex()
        .gap_2p5()
        .child(band::render(app, cx))
        .child(breakdown)
        .child(usage::rankings(app, cx))
        .child(topology::render(app, cx))
}

fn waiting_for_data(points: &[ThroughputPoint]) -> Option<&'static str> {
    match points {
        [] => Some(tr::awaiting_data()),
        [_] => Some(tr::one_sample()),
        _ if points
            .iter()
            .all(|p| p.direct_kbps == 0. && p.proxy_kbps == 0.) =>
        {
            Some(tr::idle())
        }
        _ => None,
    }
}

fn idle_action(
    ports: usize,
    legacy: bool,
    status: proxyfilter_engine::EngineStatus,
) -> (NavTab, &'static str, &'static str) {
    use crate::i18n::shell;
    use proxyfilter_engine::EngineStatus;
    if ports > 0 || (legacy && status == EngineStatus::Running) {
        (NavTab::Ports, tr::port_ready(), shell::ports())
    } else if legacy {
        (NavTab::Ports, tr::port_stopped(), shell::ports())
    } else if status == EngineStatus::Running {
        (
            NavTab::Connections,
            tr::capture_ready(),
            shell::connections(),
        )
    } else {
        (
            NavTab::Engines,
            tr::listener_help(),
            tr::listener_settings(),
        )
    }
}

pub(super) fn idle_hint(app: &ProxyFilterApp) -> (NavTab, &'static str, &'static str) {
    let legacy = crate::ui::opens_port(app.core.config.read().active_engine);
    idle_action(app.core.running_ports(), legacy, app.core.engine_status())
}

fn throughput(
    app: &ProxyFilterApp,
    points: &[ThroughputPoint],
    cx: &Context<ProxyFilterApp>,
) -> Div {
    let theme = cx.theme();
    let legend = h_flex()
        .gap_3()
        .child(route_label(common::direct(), theme.chart_2))
        .child(route_label(common::proxy(), theme.chart_1));
    let panel = v_flex().gap_3().child(section_header(
        tr::by_route(),
        tr::period(points.len()),
        Some(legend.into_any_element()),
        cx,
    ));
    if let Some(message) = waiting_for_data(points) {
        let (destination, help, button) = idle_hint(app);
        return panel.child(
            v_flex()
                .min_h(CHART_HEIGHT)
                .rounded(SUBCARD_RADIUS)
                .bg(palette::track(cx))
                .border_1()
                .border_color(theme.border)
                .p_4()
                .gap_2()
                .items_center()
                .justify_center()
                .child(
                    h_flex()
                        .size_9()
                        .rounded_full()
                        .bg(palette::status_tint(theme.primary, theme.is_dark()))
                        .items_center()
                        .justify_center()
                        .child(
                            Icon::new(AssetIcon::Activity)
                                .with_size(px(18.))
                                .text_color(theme.primary),
                        ),
                )
                .child(
                    div()
                        .text_size(BODY)
                        .font_medium()
                        .text_color(theme.foreground)
                        .child(prose(message)),
                )
                .child(hint(help, cx))
                .child(
                    Button::new("overview-listener")
                        .icon(AssetIcon::Radio)
                        .text_label(button)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.navigate(destination);
                            cx.notify();
                        })),
                ),
        );
    }
    // Interpolate linearly. A smoothed curve can overshoot actual samples.
    use crate::ui::widgets::rate_chart::{rate_chart, slot_at, Frame, Series};
    let labels = points
        .iter()
        .map(|p| SharedString::from(p.tick_label.clone()))
        .collect();
    let series = vec![
        Series {
            name: common::direct().into(),
            values: points.iter().map(|p| p.direct_kbps).collect(),
            color: theme.chart_2,
            fill_opacity: 0.18,
        },
        Series {
            name: common::proxy().into(),
            values: points.iter().map(|p| p.proxy_kbps).collect(),
            color: theme.chart_1,
            fill_opacity: 0.14,
        },
    ];
    let frame = Frame {
        grid: theme.border.opacity(0.7),
        text: theme.muted_foreground,
        panel: theme.popover,
        border: theme.border,
        label_size: CAPTION,
    };
    let len = points.len();
    let hover_bounds = app.rate_bounds.clone();
    panel.child(
        div()
            .id("overview-throughput-chart")
            .w_full()
            .on_mouse_move(cx.listener(move |this, ev: &MouseMoveEvent, _, cx| {
                let slot = slot_at(hover_bounds.get(), ev.position.x, len);
                if this.rate_hover != slot {
                    this.rate_hover = slot;
                    cx.notify();
                }
            }))
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                if !*hovered && this.rate_hover.take().is_some() {
                    cx.notify();
                }
            }))
            .child(rate_chart(
                labels,
                series,
                chart_rate,
                app.rate_hover,
                app.rate_bounds.clone(),
                frame,
                CHART_HEIGHT,
            )),
    )
}

fn route_label(label: &'static str, color: Hsla) -> Div {
    h_flex()
        .gap_1()
        .items_center()
        .text_size(CAPTION)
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

#[cfg(test)]
mod tests {
    use super::{chart_rate, waiting_for_data, ThroughputPoint};

    #[test]
    fn active_ports_do_not_send_idle_clients_to_start_a_capture_engine() {
        use super::NavTab;
        use proxyfilter_engine::EngineStatus;
        for active in [0, 1, 2] {
            let target = super::idle_action(active, false, EngineStatus::Stopped);
            assert_eq!(
                target.0,
                if active > 0 {
                    NavTab::Ports
                } else {
                    NavTab::Engines
                }
            );
        }
        assert_eq!(
            super::idle_action(0, true, EngineStatus::Stopped).0,
            NavTab::Ports
        );
        assert_eq!(
            super::idle_action(0, false, EngineStatus::Running).0,
            NavTab::Connections
        );
    }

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
    fn an_existing_history_is_translated_without_changing_samples() {
        use crate::i18n::{with_locale, Locale};
        let history = [ThroughputPoint::default(), ThroughputPoint::default()];
        with_locale(Locale::En, || {
            assert_eq!(
                waiting_for_data(&history),
                Some("No traffic during this period")
            );
            assert_eq!(chart_rate(1.5), "1.5 KiB/s");
        });
        with_locale(Locale::Zh, || {
            assert_eq!(waiting_for_data(&history), Some("采样期间没有转发流量"));
        });
    }

    #[test]
    fn chart_and_kpi_units_agree() {
        assert_eq!(chart_rate(0.), "0 B/s");
        assert_eq!(chart_rate(0.5), "512 B/s");
        assert_eq!(chart_rate(1.5), "1.5 KiB/s");
        assert_eq!(chart_rate(1536.), "1.5 MiB/s");
    }
}
