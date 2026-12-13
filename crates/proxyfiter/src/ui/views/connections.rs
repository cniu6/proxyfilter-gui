//! Session counters and the bounded, privacy-aware connection snapshot.
pub(in crate::ui) mod display;
pub(in crate::ui) mod table;
#[cfg(test)]
mod tests;

use crate::ui::components::{card, hint, mono_box, section_header};
use crate::ui::{ProtoFilter, ProxyFiterApp};
use gpui_kit::component::{
    button::{Button, ButtonCustomVariant, ButtonVariants},
    h_flex,
    theme::ActiveTheme,
    v_flex, IconName, Selectable, Sizable,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfiter_core::{ConnectionRecord, TransportProtocol};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Mode {
    List,
    Details(u64),
    Logs,
}

impl Mode {
    // An active record may later reappear as a terminal one. Forget the ID as
    // soon as it leaves the displayed snapshot rather than reopening it later.
    fn reconcile(&mut self, rows: &[&ConnectionRecord]) {
        if let Self::Details(id) = *self {
            if !rows.iter().any(|row| row.id == id) {
                *self = Self::List;
            }
        }
    }
}

fn matches_filter(filter: ProtoFilter, protocol: TransportProtocol) -> bool {
    match filter {
        ProtoFilter::All => true,
        ProtoFilter::Tcp => protocol == TransportProtocol::Tcp,
        ProtoFilter::Udp => protocol == TransportProtocol::Udp,
        ProtoFilter::Quic => protocol == TransportProtocol::Quic,
    }
}

/// Keep the protocol choice in the window; expanded details and logs are local
/// to consecutive frames of this page only. No copy of the snapshot is kept.
pub fn render(app: &ProxyFiterApp, cx: &mut Context<ProxyFiterApp>) -> impl IntoElement {
    Records {
        owner: cx.weak_entity(),
        protocol: app.proto_filter,
        filters: filters(app, cx),
    }
}

#[derive(IntoElement)]
struct Records {
    owner: WeakEntity<ProxyFiterApp>,
    protocol: ProtoFilter,
    filters: Div,
}

impl RenderOnce for Records {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Some(owner) = self.owner.upgrade() else {
            return div();
        };
        let control =
            window.use_keyed_state(("records-view", self.protocol as usize), cx, |_, _| {
                Mode::List
            });
        let app = owner.read(cx);
        let snap = &app.snapshot;
        let rows: Vec<_> = snap
            .recent_connections
            .iter()
            .filter(|row| matches_filter(self.protocol, row.protocol))
            .collect();
        let mut mode = *control.read(cx);
        mode.reconcile(&rows);
        let direct_details = app
            .core
            .config
            .read()
            .advanced_protection
            .handle_direct_connections;
        let toolbar = card(cx)
            .gap_2()
            .child(section_header(
                format!("本次运行 · 共 {} 条", snap.total_connections),
                format!(
                    "活跃 {}   ·   已关闭 {}   ·   已阻断 {}   ·   失败 {}",
                    snap.active_connections,
                    snap.closed_connections,
                    snap.blocked_connections,
                    snap.error_connections
                ),
                Some(mode_button(mode, &control).into_any_element()),
                cx,
            ))
            .child(
                h_flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(self.filters)
                    .child(hint(
                        format!(
                            "当前快照 {} / {} 条 · 活跃优先",
                            rows.len(),
                            snap.recent_connections.len()
                        ),
                        cx,
                    )),
            )
            .when(!direct_details, |panel| {
                panel.child(hint("新直连只计入汇总，不记录连接详情和应用用量。", cx))
            });
        let body = if rows.is_empty() {
            empty(snap.recent_connections.is_empty(), direct_details, cx)
        } else if mode == Mode::Logs {
            let lines = display::logs(&rows);
            card(cx)
                .child(section_header(
                    "文本日志",
                    format!("当前筛选前 {} 条 · 时间为 UTC", lines.len()),
                    None,
                    cx,
                ))
                .child(mono_box(lines, "暂无日志", cx))
        } else {
            table::render(&rows, app.compact, mode, &control, cx)
        };
        if mode != *control.read(cx) {
            // The current frame already shows the collapsed row; no second redraw.
            control.update(cx, |value, _| *value = mode);
        }
        v_flex().gap_3().child(toolbar).child(body)
    }
}

fn empty(no_records: bool, direct_details: bool, cx: &App) -> Div {
    let (title, detail) = if !no_records {
        ("当前协议没有匹配记录", "选择「全部」查看快照中的其他连接。")
    } else if !direct_details {
        ("暂无可显示的明细", "新直连已隐藏，汇总仍包含这些连接。")
    } else {
        (
            "暂无连接记录",
            "确认监听已启动，再让客户端通过 HTTP CONNECT 或 SOCKS5 接入本机地址。",
        )
    };
    card(cx).child(section_header(title, detail, None, cx))
}

fn mode_button(mode: Mode, control: &Entity<Mode>) -> Button {
    let (title, icon, next) = if mode == Mode::Logs {
        ("返回列表", IconName::ArrowLeft, Mode::List)
    } else {
        ("文本日志", IconName::FileText, Mode::Logs)
    };
    let control = control.clone();
    Button::new("connection-view")
        .small()
        .outline()
        .icon(icon)
        .label(title)
        .on_click(move |_, _, cx| select(&control, next, cx))
}

fn select(control: &Entity<Mode>, mode: Mode, cx: &mut App) {
    control.update(cx, |value, cx| {
        *value = mode;
        cx.notify();
    });
}

fn filters(app: &ProxyFiterApp, cx: &Context<ProxyFiterApp>) -> Div {
    let options = [
        (ProtoFilter::All, "全部"),
        (ProtoFilter::Tcp, "TCP"),
        (ProtoFilter::Udp, "UDP"),
        (ProtoFilter::Quic, "QUIC"),
    ];
    let theme = cx.theme();
    let selected = ButtonCustomVariant::new(cx)
        .color(theme.sidebar_accent)
        .foreground(theme.sidebar_accent_foreground)
        .active(theme.sidebar_accent)
        .hover(theme.sidebar_accent);
    // Mixed never classifies QUIC. Only offer it for an explicit source label,
    // never by port. A previously selected filter can always be cleared.
    let quic = app.proto_filter == ProtoFilter::Quic
        || app
            .snapshot
            .recent_connections
            .iter()
            .any(|row| row.protocol == TransportProtocol::Quic);
    h_flex().gap_1().children(
        options
            .into_iter()
            .filter(|(filter, _)| quic || *filter != ProtoFilter::Quic)
            .enumerate()
            .map(|(i, (filter, label))| {
                let active = app.proto_filter == filter;
                Button::new(("proto-filter", i))
                    .small()
                    .label(label)
                    .map(|button| {
                        if active {
                            button.custom(selected)
                        } else {
                            button.ghost()
                        }
                    })
                    .selected(active)
                    .accessibility_label(if active {
                        format!("已选择 {label}")
                    } else {
                        format!("筛选 {label}")
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.proto_filter = filter;
                        cx.notify();
                    }))
            }),
    )
}
