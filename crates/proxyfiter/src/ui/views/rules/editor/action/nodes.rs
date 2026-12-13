//! Proxy-node pickers shared by the TCP action and the optional UDP split.
//! UDP candidates are limited to unauthenticated SOCKS5 upstreams with UDP
//! enabled; ineligible rows render disabled and the reason shows once.
use crate::ui::{
    components::hint,
    controls::{pager, PAGE_SIZE},
    rule_draft::{udp_node_ok, ActionDraft, RuleDraft, Slot},
    widgets::pill::{tag_pill, TagTone},
    ProxyFiterApp,
};
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex, v_flex, Disableable, Sizable,
};
use gpui_kit::*;

/// Which action selector a picker edits; UDP rows filter by engine support.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Side {
    Tcp,
    Udp,
}

impl Side {
    pub(super) fn slot(self) -> Slot {
        match self {
            Self::Tcp => Slot::Action,
            Self::Udp => Slot::UdpAction,
        }
    }

    pub(super) fn is_udp(self) -> bool {
        self == Self::Udp
    }

    /// Element-id fragment; the TCP and UDP pickers render side by side.
    fn key(self) -> &'static str {
        match self {
            Self::Tcp => "tcp",
            Self::Udp => "udp",
        }
    }
}

/// `None` only for the optional UDP split while it is disabled; renderers
/// skip that side and click handlers ignore the event instead of panicking.
pub(super) fn form(draft: &mut RuleDraft, side: Side) -> Option<&mut ActionDraft> {
    match side {
        Side::Tcp => Some(&mut draft.action),
        Side::Udp => draft.udp.as_mut(),
    }
}

pub(super) fn form_ref(draft: &RuleDraft, side: Side) -> Option<&ActionDraft> {
    match side {
        Side::Tcp => Some(&draft.action),
        Side::Udp => draft.udp.as_ref(),
    }
}

fn set_page(side: Side) -> fn(&mut ProxyFiterApp, usize) {
    match side {
        Side::Tcp => |app, index| {
            if let Some(d) = &mut app.rule {
                d.action.page = index;
            }
        },
        Side::Udp => |app, index| {
            if let Some(d) = &mut app.rule {
                if let Some(udp) = &mut d.udp {
                    udp.page = index;
                }
            }
        },
    }
}

/// Display fields only; node ids never reach a label.
struct NodeRow {
    id: String,
    name: String,
    protocol: &'static str,
    udp_capable: bool,
    udp_eligible: bool,
}

fn node_rows(app: &ProxyFiterApp, page: usize) -> (usize, Vec<NodeRow>) {
    let cfg = app.core.config.read();
    let total = cfg.proxies.len();
    let start = page.min(total.saturating_sub(1) / PAGE_SIZE) * PAGE_SIZE;
    let rows = cfg
        .proxies
        .iter()
        .skip(start)
        .take(PAGE_SIZE)
        .map(|node| NodeRow {
            id: node.id.clone(),
            name: node.name.clone(),
            protocol: node.protocol.label(),
            udp_capable: node.supports_udp,
            udp_eligible: udp_node_ok(node),
        })
        .collect();
    (total, rows)
}

fn picked(form: &ActionDraft, row: &NodeRow, multi: bool) -> bool {
    if multi {
        form.adaptive.candidates.iter().any(|id| id == &row.id)
    } else {
        form.node.as_deref() == Some(row.id.as_str())
    }
}

fn node_button(
    app: &ProxyFiterApp,
    side: Side,
    row: &NodeRow,
    index: usize,
    multi: bool,
    picked_now: bool,
    cx: &Context<ProxyFiterApp>,
) -> Button {
    let id = row.id.clone();
    let status = app
        .core
        .probe_status(&row.id)
        .unwrap_or_else(|| "未探测".to_owned());
    let inner = h_flex()
        .w_full()
        .items_center()
        .gap_2()
        .min_w_0()
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_sm()
                .truncate()
                .child(row.name.clone()),
        )
        .child(hint(row.protocol, cx))
        .child(tag_pill(
            if row.udp_capable { "TCP+UDP" } else { "TCP" },
            TagTone::Neutral,
            cx,
        ))
        .child(hint(status, cx));
    let mut button = Button::new(format!("node-row-{}-{index}", side.key()))
        .w_full()
        .small()
        .child(inner);
    button = if picked_now {
        button.primary()
    } else {
        button.outline()
    };
    if side.is_udp() && !row.udp_eligible {
        return button.disabled(true);
    }
    button.on_click(cx.listener(move |this, _, _, cx| {
        if let Some(draft) = this.rule.as_mut() {
            if let Some(form) = form(draft, side) {
                if multi {
                    let candidates = &mut form.adaptive.candidates;
                    if let Some(at) = candidates.iter().position(|c| c == &id) {
                        candidates.remove(at);
                    } else {
                        candidates.push(id.clone());
                    }
                } else {
                    form.node = Some(id.clone());
                }
                draft.touch_action();
            }
        }
        cx.notify();
    }))
}

pub(super) fn node_list(
    app: &ProxyFiterApp,
    draft: &RuleDraft,
    side: Side,
    multi: bool,
    cx: &Context<ProxyFiterApp>,
) -> Div {
    let Some(form) = form_ref(draft, side) else {
        return v_flex();
    };
    let (total, rows) = node_rows(app, form.page);
    let mut body = v_flex().gap_1();
    if side.is_udp() {
        body = body.child(hint(
            "引擎只支持已启用 UDP 的无认证 SOCKS5 上游；灰显节点不可选。",
            cx,
        ));
    }
    if total == 0 {
        return body.child(hint(
            "暂无上游。可前往“代理节点”添加，返回时保留本次编辑。",
            cx,
        ));
    }
    body =
        body.child(v_flex().gap_1().children(
            rows.iter().enumerate().map(|(i, row)| {
                node_button(app, side, row, i, multi, picked(form, row, multi), cx)
            }),
        ));
    if total > PAGE_SIZE {
        body = body.child(pager(
            match side {
                Side::Tcp => "node-pager-tcp",
                Side::Udp => "node-pager-udp",
            },
            total,
            form.page,
            set_page(side),
            cx,
        ));
    }
    body
}

/// Single-select proxy node list for one action kind.
pub(super) fn proxy_picker(
    app: &ProxyFiterApp,
    draft: &RuleDraft,
    side: Side,
    cx: &Context<ProxyFiterApp>,
) -> Div {
    let title = if side.is_udp() {
        "UDP / QUIC 上游节点"
    } else {
        "代理节点"
    };
    v_flex()
        .gap_1()
        .child(hint(title, cx))
        .child(node_list(app, draft, side, false, cx))
}
