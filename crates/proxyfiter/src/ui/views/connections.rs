use crate::format::format_bytes;
use crate::ui::components::{card, mono_box, section_header, subcard};
use crate::ui::tokens::LOG_LINE_LIMIT;
use crate::ui::{ProtoFilter, ProxyFiterApp};
use gpui_kit::component::{
    Sizable, StyledExt,
    button::{Button, ButtonVariants},
    h_flex,
    tag::Tag,
    theme::ActiveTheme,
    v_flex,
};
use gpui_kit::*;
use proxyfiter_core::{ConnectionState, TransportProtocol, format_proxifier_log_line};

pub fn render(app: &ProxyFiterApp, cx: &mut Context<ProxyFiterApp>) -> impl IntoElement {
    let theme = cx.theme();
    let filtered: Vec<_> = app
        .snapshot
        .recent_connections
        .iter()
        .filter(|c| match app.proto_filter {
            ProtoFilter::All => true,
            ProtoFilter::Tcp => c.protocol == TransportProtocol::Tcp,
            ProtoFilter::Udp => c.protocol == TransportProtocol::Udp,
            ProtoFilter::Quic => c.protocol == TransportProtocol::Quic,
        })
        .collect();

    let log_lines: Vec<String> = filtered
        .iter()
        .take(LOG_LINE_LIMIT)
        .map(|c| format_proxifier_log_line(c))
        .collect();

    let toolbar = subcard(cx)
        .child(
            h_flex().gap_2().children(
                [
                    (ProtoFilter::All, "全部协议"),
                    (ProtoFilter::Tcp, "TCP"),
                    (ProtoFilter::Udp, "UDP"),
                    (ProtoFilter::Quic, "QUIC / HTTP3"),
                ]
                .into_iter()
                .enumerate()
                .map(|(idx, (f, label))| {
                    let btn = Button::new(("proto-filter", idx))
                        .small()
                        .label(label)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.proto_filter = f;
                            cx.notify();
                        }));
                    if app.proto_filter == f {
                        btn.primary()
                    } else {
                        btn.outline()
                    }
                }),
            ),
        )
        .child(
            h_flex()
                .gap_2()
                .items_center()
                .child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(format!("{} 条流记录", filtered.len())),
                )
                .child(
                    Button::new("btn-clear-conns")
                        .outline()
                        .small()
                        .label("清空记录")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.core.telemetry.clear_all();
                            this.snapshot = this.core.telemetry.snapshot(64);
                            cx.notify();
                        })),
                ),
        );

    let table = v_flex()
        .rounded(crate::ui::tokens::SUBCARD_RADIUS)
        .bg(theme.secondary)
        .border_1()
        .border_color(theme.border)
        .overflow_hidden()
        .child(
            h_flex()
                .px_3()
                .py_2()
                .bg(theme.list_head)
                .border_b_1()
                .border_color(theme.border)
                .text_xs()
                .font_semibold()
                .text_color(theme.muted_foreground)
                .child(div().w(px(130.)).child("进程 / PID"))
                .child(div().w(px(70.)).child("协议"))
                .child(div().flex_1().child("目标主机:端口"))
                .child(div().w(px(170.)).child("命中规则 / 动作"))
                .child(div().w(px(100.)).child("引擎"))
                .child(div().w(px(130.)).child("下行 / RTT")),
        )
        .children(filtered.iter().enumerate().map(|(i, conn)| {
            let row_bg = if i % 2 == 1 {
                theme.list_even
            } else {
                theme.secondary
            };
            h_flex()
                .px_3()
                .py_2()
                .bg(row_bg)
                .border_b_1()
                .border_color(theme.border.opacity(0.4))
                .items_center()
                .text_xs()
                .child(
                    div()
                        .w(px(130.))
                        .font_medium()
                        .text_color(theme.foreground)
                        .child(format!("{} ({})", conn.process_name, conn.pid)),
                )
                .child(
                    div()
                        .w(px(70.))
                        .child(Tag::info().small().outline().child(conn.protocol.label())),
                )
                .child(
                    div()
                        .flex_1()
                        .text_color(theme.foreground)
                        .child(format!("{}:{}", conn.dst_host, conn.dst_port)),
                )
                .child(
                    div()
                        .w(px(170.))
                        .text_color(theme.primary)
                        .child(conn.action_label.clone()),
                )
                .child(
                    div()
                        .w(px(100.))
                        .text_color(theme.muted_foreground)
                        .child(conn.engine_used.short_name()),
                )
                .child(
                    div()
                        .w(px(130.))
                        .text_color(match conn.state {
                            ConnectionState::Active => theme.success,
                            ConnectionState::Blocked => theme.danger,
                            _ => theme.muted_foreground,
                        })
                        .child(format!(
                            "{} · {}ms",
                            format_bytes(conn.down_bytes),
                            conn.rtt_ms
                        )),
                )
        }));

    let log_panel = card(cx)
        .child(section_header(
            "Proxifier 风格结构化实时事件日志",
            "记录环回阻断、IPv6 防泄漏拦截、正常关闭字节数与连接存活时长",
            None,
            cx,
        ))
        .child(mono_box(
            log_lines,
            "暂无连接事件（可通过 Mixed 端口 127.0.0.1:17890 发起代理请求，或在顶栏开启演示数据查看格式）",
            cx,
        ));

    v_flex()
        .gap_3()
        .child(toolbar)
        .child(table)
        .child(log_panel)
}
