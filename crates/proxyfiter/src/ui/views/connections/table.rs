//! The heading and every row use the same column widths, including at 760 px.
use super::{common, display, select, tr, Mode};
use crate::format::format_bytes;
use crate::ui::components::{card, hint};
use crate::ui::palette;
use crate::ui::tokens::{CAPTION, ROW_RADIUS};
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex,
    theme::ActiveTheme,
    v_flex, Sizable, StyledExt,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfiter_core::{ConnectionRecord, ConnectionState};

const PROTOCOL: Pixels = px(64.);
const RESULT: Pixels = px(56.);
const TRAFFIC: Pixels = px(100.);
const DURATION: Pixels = px(76.);
const TOGGLE: Pixels = px(64.);

pub(super) fn render(
    rows: &[&ConnectionRecord],
    compact: bool,
    mode: Mode,
    control: &Entity<Mode>,
    cx: &App,
) -> Div {
    card(cx)
        .gap_0()
        .py_1()
        .child(heading(compact, cx))
        .children(rows.iter().map(|row| {
            let open = mode == Mode::Details(row.id);
            v_flex()
                .border_t_1()
                .border_color(cx.theme().border)
                .child(record(row, compact, open, control, cx))
                .when(open, |cell| cell.child(details(row, cx)))
        }))
}

pub(in crate::ui) fn line() -> Div {
    h_flex()
        .w_full()
        .min_w_0()
        .items_center()
        .text_size(CAPTION)
        .py_2()
        .gap_2()
}

pub(in crate::ui) fn flexible() -> Div {
    v_flex().gap_1().flex_1().min_w_0()
}

pub(in crate::ui) fn fixed(width: Pixels) -> Div {
    v_flex().gap_1().w(width).flex_shrink_0()
}

fn heading(compact: bool, cx: &App) -> Div {
    line()
        .font_medium()
        .text_color(cx.theme().muted_foreground)
        .child(flexible().child(if compact { tr::app_target() } else { tr::app() }))
        .when(!compact, |row| row.child(flexible().child(tr::target())))
        .child(fixed(PROTOCOL).child(if compact {
            tr::protocol_result()
        } else {
            common::protocol()
        }))
        .child(flexible().child(tr::action_rule()))
        .when(!compact, |row| row.child(fixed(RESULT).child(tr::result())))
        .child(fixed(TRAFFIC).text_right().child(tr::traffic()))
        .child(fixed(DURATION).text_right().child(tr::duration()))
        .child(fixed(TOGGLE).text_center().child(tr::view()))
}

pub(in crate::ui) fn clipped(value: impl Into<SharedString>) -> Div {
    div()
        .min_w_0()
        .truncate()
        .text_ellipsis_middle()
        .child(value.into())
}

fn result(state: ConnectionState, cx: &App) -> Div {
    let theme = cx.theme();
    let color = match state {
        ConnectionState::Active => theme.success,
        ConnectionState::Closed => theme.muted_foreground,
        ConnectionState::Blocked => theme.warning,
        ConnectionState::Error => theme.danger,
    };
    h_flex()
        .px_1p5()
        .py_0p5()
        .rounded(px(4.))
        .bg(palette::status_tint(color, theme.is_dark()))
        .text_color(color)
        .font_medium()
        .child(display::state_label(state))
}

fn proto_badge(protocol: proxyfiter_core::TransportProtocol, cx: &App) -> Div {
    let theme = cx.theme();
    let mc = palette::metric_colors(cx);
    let color = match protocol {
        proxyfiter_core::TransportProtocol::Tcp => mc.down,
        proxyfiter_core::TransportProtocol::Udp => mc.up,
        proxyfiter_core::TransportProtocol::Quic => mc.active,
        proxyfiter_core::TransportProtocol::Icmp | proxyfiter_core::TransportProtocol::Any => {
            theme.muted_foreground
        }
    };
    h_flex()
        .w(px(46.))
        .justify_center()
        .px_1p5()
        .py_0p5()
        .rounded(px(4.))
        .bg(palette::status_tint(color, theme.is_dark()))
        .text_color(color)
        .text_size(px(11.))
        .font_medium()
        .child(common::transport(protocol))
}

fn record(
    row: &ConnectionRecord,
    compact: bool,
    open: bool,
    control: &Entity<Mode>,
    cx: &App,
) -> Div {
    let muted = cx.theme().muted_foreground;
    let target = display::endpoint(&row.dst_host, row.dst_port);
    let process = flexible().child(clipped(display::process_name(row).to_owned()).font_medium());
    let hover_bg = cx.theme().secondary_hover;
    let mut cols = line().px_2().hover(move |s| s.bg(hover_bg));
    if compact {
        cols = cols
            .child(process.child(clipped(target).text_color(muted)))
            .child(
                fixed(PROTOCOL)
                    .child(proto_badge(row.protocol, cx))
                    .child(result(row.state, cx)),
            );
    } else {
        let pid = if row.pid == 0 {
            tr::unknown_pid().to_owned()
        } else {
            format!("PID {}", row.pid)
        };
        cols = cols
            .child(process.child(hint(pid, cx)))
            .child(
                flexible()
                    .child(clipped(target))
                    .child(hint(crate::ui::mode_label(row.engine_used), cx)),
            )
            .child(fixed(PROTOCOL).child(proto_badge(row.protocol, cx)));
    }
    let path = flexible()
        .child(clipped(display::action(row)))
        .child(clipped(display::rule(row)).text_color(muted));
    let traffic = fixed(TRAFFIC)
        .text_right()
        .child(format!("↓ {}", format_bytes(row.down_bytes)))
        .child(hint(format!("↑ {}", format_bytes(row.up_bytes)), cx));
    let duration = fixed(DURATION)
        .text_right()
        .child(clipped(display::elapsed(row.lifetime_ms)));
    let id = row.id;
    let label = if open { tr::hide() } else { tr::details() };
    let next = if open { Mode::List } else { Mode::Details(id) };
    let control = control.clone();
    let button = Button::new(("connection-detail", id))
        .small()
        .ghost()
        .w(TOGGLE)
        .label(label)
        .toggled(open)
        .accessibility_label(tr::toggle(label, id))
        .on_click(move |_, _, cx| select(&control, next, cx));
    cols.child(path)
        .when(!compact, |cols| {
            cols.child(fixed(RESULT).child(result(row.state, cx)))
        })
        .child(traffic)
        .child(duration)
        .child(button)
}

fn details(row: &ConnectionRecord, cx: &App) -> Div {
    v_flex()
        .min_w_0()
        .bg(cx.theme().muted)
        .rounded(ROW_RADIUS)
        .p_3()
        .mb_2()
        .gap_1()
        .text_size(CAPTION)
        .child(div().font_semibold().child(tr::fields()))
        .children(display::details(row).into_iter().map(|(label, value)| {
            h_flex()
                .items_start()
                .gap_3()
                .child(hint(label, cx).w(px(116.)).flex_shrink_0())
                .child(div().min_w_0().flex_1().child(value))
        }))
}
