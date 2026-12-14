//! Session counters and the bounded, privacy-aware connection snapshot.
pub(in crate::ui) mod display;
pub(in crate::ui) mod table;
#[cfg(test)]
mod tests;

use crate::i18n::{common, connections as tr, overview};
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
                tr::session(snap.total_connections),
                tr::totals(
                    snap.active_connections,
                    snap.closed_connections,
                    snap.blocked_connections,
                    snap.error_connections,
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
                        tr::snapshot(rows.len(), snap.recent_connections.len()),
                        cx,
                    )),
            )
            .when(!direct_details, |panel| {
                panel.child(hint(tr::private_direct(), cx))
            });
        let body = if rows.is_empty() {
            empty(snap.recent_connections.is_empty(), direct_details, cx)
        } else if mode == Mode::Logs {
            let lines = display::logs(&rows);
            card(cx)
                .child(section_header(
                    tr::logs(),
                    tr::log_limit(lines.len()),
                    None,
                    cx,
                ))
                .child(mono_box(lines, tr::no_logs(), cx))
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
        (tr::no_matches(), tr::change_filter())
    } else if !direct_details {
        (tr::no_details(), tr::hidden())
    } else {
        (tr::empty(), overview::listener_help())
    };
    card(cx).child(section_header(title, detail, None, cx))
}

fn mode_button(mode: Mode, control: &Entity<Mode>) -> Button {
    let (title, icon, next) = if mode == Mode::Logs {
        (tr::back(), IconName::ArrowLeft, Mode::List)
    } else {
        (tr::logs(), IconName::FileText, Mode::Logs)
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
        (ProtoFilter::All, common::all()),
        (ProtoFilter::Tcp, common::transport(TransportProtocol::Tcp)),
        (ProtoFilter::Udp, common::transport(TransportProtocol::Udp)),
        (
            ProtoFilter::Quic,
            common::transport(TransportProtocol::Quic),
        ),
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
                        tr::selected(label)
                    } else {
                        tr::filter(label)
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.proto_filter = filter;
                        cx.notify();
                    }))
            }),
    )
}
