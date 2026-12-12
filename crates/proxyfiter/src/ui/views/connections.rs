//! Session counters and the bounded, privacy-aware connection snapshot.
use crate::format::format_bytes;
use crate::ui::components::{card, hint, mono_box, section_header};
use crate::ui::tokens::LOG_LINE_LIMIT;
use crate::ui::{ProtoFilter, ProxyFiterApp};
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex,
    tag::Tag,
    theme::ActiveTheme,
    v_flex, Sizable, StyledExt,
};
use gpui_kit::*;
use proxyfiter_core::{
    format_proxifier_log_line, ConnectionRecord, ConnectionState, TransportProtocol,
};

/// Filter the visible snapshot only. Aggregate counts always cover this session.
pub fn render(app: &ProxyFiterApp, cx: &mut Context<ProxyFiterApp>) -> impl IntoElement {
    let snap = &app.snapshot;
    let rows: Vec<_> = snap
        .recent_connections
        .iter()
        .filter(|row| match app.proto_filter {
            ProtoFilter::All => true,
            ProtoFilter::Tcp => row.protocol == TransportProtocol::Tcp,
            ProtoFilter::Udp => row.protocol == TransportProtocol::Udp,
            ProtoFilter::Quic => row.protocol == TransportProtocol::Quic,
        })
        .collect();
    let mut toolbar = card(cx)
        .child(section_header(
            format!("本次运行 · 共 {} 条", snap.total_connections),
            format!(
                "活跃 {}   ·   已关闭 {}   ·   已阻断 {}   ·   失败 {}",
                snap.active_connections,
                snap.closed_connections,
                snap.blocked_connections,
                snap.error_connections
            ),
            None,
            cx,
        ))
        .child(
            h_flex()
                .flex_wrap()
                .justify_between()
                .items_center()
                .gap_2()
                .child(filters(app.proto_filter, cx))
                .child(hint(
                    format!(
                        "当前列表 {} / {} 条 · 活跃优先",
                        rows.len(),
                        snap.recent_connections.len()
                    ),
                    cx,
                )),
        );
    if !app
        .core
        .config
        .read()
        .advanced_protection
        .handle_direct_connections
    {
        toolbar = toolbar.child(hint("新直连仅计入汇总，不记录连接详情和应用用量。", cx));
    }
    let page = v_flex().gap_3().child(toolbar);
    if rows.is_empty() {
        let (title, detail) = if snap.recent_connections.is_empty() {
            (
                "暂无连接记录",
                "在监听引擎页确认服务已运行，并将客户端的 HTTP 或 SOCKS5 代理设为当前监听地址。",
            )
        } else {
            ("当前列表没有匹配的协议", "选择「全部」查看其他连接。")
        };
        return page.child(card(cx).child(section_header(title, detail, None, cx)));
    }
    let list = card(cx)
        .gap_0()
        .py_1()
        .children(rows.iter().enumerate().map(|(index, item)| {
            let mut row = connection(item, app.compact, cx);
            if index > 0 {
                row = row.border_t_1().border_color(cx.theme().border);
            }
            row
        }));
    let lines: Vec<_> = rows
        .iter()
        .take(LOG_LINE_LIMIT)
        .map(|row| format_proxifier_log_line(row))
        .collect();
    let logs = card(cx)
        .child(section_header(
            "连接日志",
            format!("对应当前列表前 {} 条 · UTC 时间", lines.len()),
            None,
            cx,
        ))
        .child(mono_box(lines, "暂无日志", cx));
    page.child(list).child(logs)
}

fn filters(active: ProtoFilter, cx: &Context<ProxyFiterApp>) -> Div {
    let options = [
        (ProtoFilter::All, "全部"),
        (ProtoFilter::Tcp, "TCP"),
        (ProtoFilter::Udp, "UDP"),
        (ProtoFilter::Quic, "QUIC"),
    ];
    h_flex()
        .gap_2()
        .children(options.into_iter().enumerate().map(|(i, (filter, label))| {
            let button = Button::new(("proto-filter", i))
                .small()
                .label(label)
                .accessibility_label(if active == filter {
                    format!("已选择 {label}")
                } else {
                    format!("筛选 {label}")
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.proto_filter = filter;
                    cx.notify();
                }));
            if active == filter {
                button.primary()
            } else {
                button.outline()
            }
        }))
}

fn connection(row: &ConnectionRecord, compact: bool, cx: &App) -> Div {
    let theme = cx.theme();
    let (state, color) = match row.state {
        ConnectionState::Active => ("活跃", theme.success),
        ConnectionState::Closed => ("已关闭", theme.muted_foreground),
        ConnectionState::Blocked => ("已阻断", theme.danger),
        ConnectionState::Error => ("失败", theme.danger),
    };
    let status = v_flex()
        .gap_1()
        .items_center()
        .flex_shrink_0()
        .child(Tag::info().small().outline().child(row.protocol.label()))
        .child(div().text_color(color).child(state));
    let process = match row.pid {
        0 if row.process_name == "mixed-client" => "未识别进程".to_owned(),
        0 => row.process_name.clone(),
        pid => format!("{} · PID {pid}", row.process_name),
    };
    let target = v_flex()
        .gap_1()
        .min_w_0()
        .child(
            div()
                .font_medium()
                .truncate()
                .text_ellipsis_middle()
                .child(endpoint(&row.dst_host, row.dst_port)),
        )
        .child(hint(format!("{process} · {}", row.engine_used.short_name()), cx).truncate());
    let mut path = v_flex()
        .gap_1()
        .min_w_0()
        .child(div().truncate().child(row.action_label.clone()));
    if !row.rule_name.is_empty() {
        path = path.child(hint(format!("规则 · {}", row.rule_name), cx).truncate());
    }
    let mut usage = v_flex()
        .gap_1()
        .flex_shrink_0()
        .text_right()
        .child(format!("下行 {}", format_bytes(row.down_bytes)))
        .child(hint(format!("上行 {}", format_bytes(row.up_bytes)), cx));
    // Both TCP and UDP measure outbound setup, not a packet round trip.
    if row.rtt_ms > 0 {
        usage = usage.child(hint(format!("建立耗时 {} ms", row.rtt_ms), cx));
    }
    let details = if compact {
        v_flex().gap_1().child(target).child(path)
    } else {
        h_flex().gap_3().child(target.flex_1()).child(path.flex_1())
    };
    h_flex()
        .py_2()
        .gap_3()
        .items_center()
        .text_xs()
        .child(status)
        .child(details.min_w_0().flex_1())
        .child(usage)
}

fn endpoint(host: &str, port: u16) -> String {
    if host.contains(':') && !host.starts_with('[') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    }
}

#[cfg(test)]
mod tests {
    use super::endpoint;

    #[test]
    fn show_an_unambiguous_target_and_port() {
        assert_eq!(endpoint("example.org", 443), "example.org:443");
        assert_eq!(endpoint("::1", 80), "[::1]:80");
        assert_eq!(endpoint("[::1]", 80), "[::1]:80");
    }
}
