//! The heading and every row use the same column widths, including at 760 px.
use super::{display, select, Mode};
use crate::format::format_bytes;
use crate::ui::components::{card, hint};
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
const RESULT: Pixels = px(52.);
const TRAFFIC: Pixels = px(100.);
const DURATION: Pixels = px(76.);
const TOGGLE: Pixels = px(46.);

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
        .child(flexible().child(if compact { "应用 / 目标" } else { "应用" }))
        .when(!compact, |row| row.child(flexible().child("目标")))
        .child(fixed(PROTOCOL).child(if compact { "协议 / 结果" } else { "协议" }))
        .child(flexible().child("动作 / 规则"))
        .when(!compact, |row| row.child(fixed(RESULT).child("结果")))
        .child(fixed(TRAFFIC).text_right().child("下行 / 上行"))
        .child(fixed(DURATION).text_right().child("持续时长"))
        .child(fixed(TOGGLE).text_center().child("查看"))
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
    div().text_color(color).child(display::state_label(state))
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
    let mut cols = line();
    if compact {
        cols = cols
            .child(process.child(clipped(target).text_color(muted)))
            .child(
                fixed(PROTOCOL)
                    .child(row.protocol.label())
                    .child(result(row.state, cx)),
            );
    } else {
        let pid = if row.pid == 0 {
            "PID 未知".into()
        } else {
            format!("PID {}", row.pid)
        };
        cols = cols
            .child(process.child(hint(pid, cx)))
            .child(
                flexible()
                    .child(clipped(target))
                    .child(hint(row.engine_used.short_name(), cx)),
            )
            .child(fixed(PROTOCOL).child(row.protocol.label()));
    }
    let path = flexible()
        .child(clipped(display::action(row).to_owned()))
        .child(clipped(display::recorded(&row.rule_name).to_owned()).text_color(muted));
    let traffic = fixed(TRAFFIC)
        .text_right()
        .child(format!("↓ {}", format_bytes(row.down_bytes)))
        .child(hint(format!("↑ {}", format_bytes(row.up_bytes)), cx));
    let duration = fixed(DURATION)
        .text_right()
        .child(clipped(display::elapsed(row.lifetime_ms)));
    let id = row.id;
    let label = if open { "收起" } else { "详情" };
    let next = if open { Mode::List } else { Mode::Details(id) };
    let control = control.clone();
    let button = Button::new(("connection-detail", id))
        .small()
        .ghost()
        .w(TOGGLE)
        .label(label)
        .toggled(open)
        .accessibility_label(format!("{label}：连接 {id} 的已记录内容"))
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
        .child(
            div()
                .font_semibold()
                .child("已记录内容 · 每个文本字段最多 512 字节"),
        )
        .children(display::details(row).into_iter().map(|(label, value)| {
            h_flex()
                .items_start()
                .gap_3()
                .child(hint(label, cx).w(px(96.)).flex_shrink_0())
                .child(div().min_w_0().flex_1().child(value))
        }))
}
