//! Proxy-node pickers shared by the TCP action and the optional UDP split.
//! Where the selector decides UDP, only SOCKS5 and Shadowsocks nodes can be
//! picked; each other row says why. A node whose UDP switch is off can be
//! picked, and saving the rule turns the switch on.
use crate::i18n::rules::editor as tr;
use crate::ui::tokens::CAPTION;
use crate::ui::{
    components::hint,
    controls::{pick_list_height, PICK_ROW_H},
    rule_draft::{ActionDraft, RuleDraft, Slot, UdpFit},
    widgets::pill::TagTone,
    widgets::upstream_picker::{self, RowFit, TargetKind, UpstreamRow},
    ProxyFilterApp,
};
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::{button::Button, theme::ActiveTheme, v_flex};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfilter_core::TransportProtocol;

/// Which action selector a picker edits.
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

    /// Whether this selector's choice carries UDP: the UDP split, or the only
    /// action of a UDP rule.
    pub(super) fn carries_udp(self, draft: &RuleDraft) -> bool {
        self.is_udp() || draft.protocol == TransportProtocol::Udp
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

fn picked(form: &ActionDraft, row: &UpstreamRow, multi: bool) -> bool {
    if multi {
        form.adaptive.candidates.iter().any(|id| id == &row.id)
    } else {
        form.node.as_deref() == Some(row.id.as_str())
    }
}

fn node_button(
    app: &ProxyFilterApp,
    side: Side,
    row: &UpstreamRow,
    multi: bool,
    picked_now: bool,
    cx: &Context<ProxyFilterApp>,
) -> Button {
    let id = row.id.clone();
    let draft = app.rule.as_ref();
    let udp = draft.is_some_and(|d| side.carries_udp(d));
    let enabling = udp && picked_now && draft.is_some_and(|d| d.udp_enable.contains(&row.id));
    let tag = row.fit.capability_tag(udp, enabling);
    let status = upstream_picker::row_status(app, row, udp);
    let tone = if enabling || (udp && row.fit == RowFit::Node(UdpFit::Disabled)) {
        TagTone::Warning
    } else if row.kind != TargetKind::Node {
        TagTone::Accent
    } else {
        TagTone::Neutral
    };
    let disabled = udp && !row.fit.pickable_udp();
    let button = upstream_picker::row_button(
        format!("node-row-{}-{}", side.key(), row.id),
        row,
        upstream_picker::RowDisplay {
            tag,
            tone,
            status,
            selected: picked_now,
            disabled,
        },
        cx,
    );
    if disabled {
        return button;
    }
    let needs_enable = udp && row.fit == RowFit::Node(UdpFit::Disabled);
    button.on_click(cx.listener(move |this, _, _, cx| {
        if let Some(draft) = this.rule.as_mut() {
            if needs_enable {
                draft.udp_enable.insert(id.clone());
            }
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
    app: &ProxyFilterApp,
    draft: &RuleDraft,
    side: Side,
    multi: bool,
    cx: &Context<ProxyFilterApp>,
) -> Div {
    let Some(form) = form_ref(draft, side) else {
        return v_flex();
    };
    let cfg = app.core.config.read();
    let rows = std::rc::Rc::new(upstream_picker::collect_rows(&cfg, !multi));
    drop(cfg);
    let total = rows.len();
    let mut body = v_flex().gap_1();
    let udp = side.carries_udp(draft);
    if udp {
        body = body.child(hint(tr::udp_node_hint(), cx));
    }
    if total == 0 {
        return body.child(hint(tr::no_upstreams(), cx));
    }
    // Virtual list: only rows inside the bounded viewport are built, and the
    // selection lives in the draft by node id, never by row index.
    let enabling = udp
        && rows.iter().any(|row| {
            row.fit == RowFit::Node(UdpFit::Disabled)
                && picked(form, row, multi)
                && draft.udp_enable.contains(&row.id)
        });
    let list_id = match side {
        Side::Tcp => "node-list-tcp",
        Side::Udp => "node-list-udp",
    };
    let list = uniform_list(
        list_id,
        total,
        cx.processor(
            move |this: &mut ProxyFilterApp, range: std::ops::Range<usize>, _, cx| {
                range
                    .filter_map(|i| rows.get(i))
                    .map(|row| {
                        let now = this
                            .rule
                            .as_ref()
                            .and_then(|d| form_ref(d, side))
                            .is_some_and(|f| picked(f, row, multi));
                        div()
                            .h(PICK_ROW_H)
                            .py(px(2.))
                            .child(node_button(this, side, row, multi, now, cx))
                            .into_any_element()
                    })
                    .collect::<Vec<_>>()
            },
        ),
    )
    .track_scroll(&form.scroll)
    .size_full();
    body.child(
        div()
            .relative()
            .w_full()
            .h(pick_list_height(total))
            .child(list)
            .vertical_scrollbar(&form.scroll),
    )
    .when(enabling, |body| {
        body.child(
            div()
                .text_size(CAPTION)
                .text_color(cx.theme().warning)
                .child(tr::udp_enable_note()),
        )
    })
}
/// Single-select proxy node list for one action kind.
pub(super) fn proxy_picker(
    app: &ProxyFilterApp,
    draft: &RuleDraft,
    side: Side,
    cx: &Context<ProxyFilterApp>,
) -> Div {
    let title = if side.is_udp() {
        tr::udp_upstream_nodes()
    } else {
        tr::proxy_nodes()
    };
    v_flex()
        .gap_1()
        .child(hint(title, cx))
        .child(node_list(app, draft, side, false, cx))
}
