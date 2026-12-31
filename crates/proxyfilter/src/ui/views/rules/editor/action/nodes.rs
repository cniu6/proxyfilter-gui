//! Proxy-node pickers shared by the TCP action and the optional UDP split.
//! Where the selector decides UDP, only SOCKS5 and Shadowsocks nodes can be
//! picked; each other row says why. A node whose UDP switch is off can be
//! picked, and saving the rule turns the switch on.
use crate::i18n::{common, nodes as n_tr, rules::editor as tr};
use crate::ui::tokens::CAPTION;
use crate::ui::widgets::control::ControlExt;
use crate::ui::widgets::upstream_picker::{
    self, collect_rows, field_trigger, Panel, RowFit, TargetKind, UpstreamRow,
};
use crate::ui::{
    components::hint,
    rule_draft::{ActionDraft, RuleDraft, Slot, UdpFit},
    ProxyFilterApp,
};
use gpui_kit::component::{button::Button, h_flex, theme::ActiveTheme, v_flex, IconName};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfilter_core::TransportProtocol;
use std::rc::Rc;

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

fn picked(form: &ActionDraft, multi: bool) -> Vec<String> {
    if multi {
        form.adaptive.candidates.clone()
    } else {
        form.node.iter().cloned().collect()
    }
}

/// Rows offered here: an adaptive group is made of single nodes.
fn offered(app: &ProxyFilterApp, multi: bool) -> Vec<UpstreamRow> {
    let mut rows = collect_rows(&app.core.config.read());
    if multi {
        rows.retain(|row| row.kind == TargetKind::Node);
    }
    rows
}

fn pick(this: &mut ProxyFilterApp, side: Side, row: &UpstreamRow, multi: bool) {
    let Some(draft) = this.rule.as_mut() else {
        return;
    };
    let needs_enable = side.carries_udp(draft) && row.fit == RowFit::Node(UdpFit::Disabled);
    let Some(form) = form(draft, side) else {
        return;
    };
    if multi {
        let candidates = &mut form.adaptive.candidates;
        if let Some(at) = candidates.iter().position(|c| c == &row.id) {
            candidates.remove(at);
        } else {
            candidates.push(row.id.clone());
        }
    } else {
        form.node = Some(row.id.clone());
        this.upstream_menu = None;
    }
    if needs_enable {
        draft.udp_enable.insert(row.id.clone());
    }
    draft.touch_action();
}

/// The panel of one side's dropdown, from the draft as it is now.
fn panel(app: &ProxyFilterApp, side: Side, multi: bool) -> Panel {
    let mut panel = Panel::new(
        offered(app, multi),
        Rc::new(move |this, row, _, _, cx| {
            pick(this, side, row, multi);
            cx.notify();
        }),
    );
    panel.multi = multi;
    panel.udp_enables = true;
    if let Some(draft) = &app.rule {
        panel.udp = side.carries_udp(draft);
        panel.enabling = draft.udp_enable.iter().cloned().collect();
        if let Some(form) = form_ref(draft, side) {
            panel.selected = picked(form, multi);
        }
    }
    panel
}

/// The dropdown of one side, with the notes about UDP under it. Multi-select
/// lists what is picked as removable buttons.
pub(super) fn node_select(
    app: &ProxyFilterApp,
    draft: &RuleDraft,
    side: Side,
    multi: bool,
    cx: &Context<ProxyFilterApp>,
) -> Div {
    let Some(form) = form_ref(draft, side) else {
        return v_flex();
    };
    let rows = offered(app, multi);
    let selected = picked(form, multi);
    let udp = side.carries_udp(draft);
    let mut body = v_flex().gap_1();
    if udp {
        body = body.child(hint(tr::udp_node_hint(), cx));
    }
    let key = format!(
        "rule-{}-{}",
        if multi { "adaptive" } else { "node" },
        side.key()
    );
    let id = SharedString::from(format!("{key}-trigger"));
    let trigger = if multi {
        Button::new(id)
            .dropdown_caret(true)
            .text_label(if selected.is_empty() {
                n_tr::picker_choose().to_owned()
            } else {
                n_tr::selected_count(selected.len())
            })
    } else {
        let current = rows.iter().find(|row| selected.contains(&row.id));
        field_trigger(app, id, current, n_tr::picker_choose(), cx)
    };
    let dropdown = upstream_picker::dropdown(
        app,
        key,
        trigger,
        false,
        move |app, _, _| panel(app, side, multi),
        cx,
    );
    body = body.child(div().w_full().max_w(px(640.)).child(dropdown));
    if multi && !selected.is_empty() {
        let chips = selected
            .iter()
            .filter_map(|id| rows.iter().find(|row| &row.id == id))
            .map(|row| {
                let row = row.clone();
                Button::new(SharedString::from(format!(
                    "rule-candidate-{}-{}",
                    side.key(),
                    row.id
                )))
                .dense()
                .icon(IconName::Close)
                .text_label(row.name.clone())
                .accessibility_label(format!("{} · {}", common::remove(), row.name))
                .on_click(cx.listener(move |this, _, _, cx| {
                    pick(this, side, &row, true);
                    cx.notify();
                }))
            });
        body = body.child(h_flex().flex_wrap().gap_1p5().children(chips));
    }
    let enabling = udp
        && rows.iter().any(|row| {
            row.fit == RowFit::Node(UdpFit::Disabled)
                && selected.contains(&row.id)
                && draft.udp_enable.contains(&row.id)
        });
    body.when(enabling, |body| {
        body.child(
            div()
                .text_size(CAPTION)
                .text_color(cx.theme().warning)
                .child(tr::udp_enable_note()),
        )
    })
}

/// Single-select proxy dropdown for one action kind.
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
        .child(node_select(app, draft, side, false, cx))
}
