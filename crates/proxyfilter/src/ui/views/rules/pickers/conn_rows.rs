//! Row bodies for the connection picker: the read-only recent snapshot and
//! the virtualized, filtered kernel table. Rows reuse the connections table's
//! column helpers so both surfaces align identically.
use super::conn_data::{self, RecentRow, SysRow};
use crate::i18n::rules::pickers as tr;
use crate::ui::{
    components::hint,
    controls::{pick_list_height, PICK_ROW_H},
    views::connections::table,
    ProxyFilterApp,
};
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::{button::Button, h_flex, switch::Switch, v_flex, StyledExt};
use gpui_kit::*;

const PORT: Pixels = px(48.);
const PROTO: Pixels = px(56.);
const STATE: Pixels = px(64.);

pub(super) fn recent_body(app: &ProxyFilterApp, cx: &Context<ProxyFilterApp>) -> Div {
    let conn = &app.rule_screen.connections;
    let rows = std::rc::Rc::new(conn_data::recent_rows(
        &app.snapshot.recent_connections,
        &conn.query(cx),
    ));
    let total = rows.len();
    let body = v_flex().gap_1();
    if total == 0 {
        let text = if app.snapshot.recent_connections.is_empty() {
            tr::no_recent()
        } else {
            tr::no_connection_matches()
        };
        return body.child(hint(text, cx));
    }
    // Virtual list: bounded viewport matching the system tab; picked identity
    // is the connection record id (`PickedKey::Recent`), never the row slot.
    let list = uniform_list(
        "conn-recent-list",
        total,
        cx.processor(
            move |this: &mut ProxyFilterApp, range: std::ops::Range<usize>, _, cx| {
                range
                    .filter_map(|i| rows.get(i))
                    .map(|row| {
                        div()
                            .h(PICK_ROW_H)
                            .py(px(2.))
                            .child(recent_pick(this, row, cx))
                            .into_any_element()
                    })
                    .collect::<Vec<_>>()
            },
        ),
    )
    .track_scroll(&conn.scroll)
    .size_full();
    body.child(
        div()
            .relative()
            .w_full()
            .h(pick_list_height(total))
            .child(list)
            .vertical_scrollbar(&conn.scroll),
    )
}

fn recent_pick(app: &ProxyFilterApp, row: &RecentRow, cx: &Context<ProxyFilterApp>) -> Button {
    let a11y = format!(
        "{} · {} · {} · {} · {} · {}",
        row.process_label,
        row.host_label,
        row.port_label,
        row.protocol_label,
        row.action_label,
        row.rule_label,
    );
    let content = table::line()
        .child(table::flexible().child(table::clipped(row.process_label.clone()).font_medium()))
        .child(table::flexible().child(table::clipped(row.host_label.clone())))
        .child(table::fixed(PORT).child(row.port_label.clone()))
        .child(table::fixed(PROTO).child(row.protocol_label))
        .child(
            table::flexible()
                .child(table::clipped(row.action_label.clone()))
                .child(hint(row.rule_label.clone(), cx)),
        );
    pick_button(
        app,
        ("conn-recent", row.id as usize),
        &row.picked,
        a11y,
        content,
        cx,
    )
}

pub(super) fn system_body(app: &ProxyFilterApp, cx: &Context<ProxyFilterApp>) -> Div {
    let conn = &app.rule_screen.connections;
    let mut body = v_flex().gap_2().child(
        h_flex()
            .gap_3()
            .items_center()
            .flex_wrap()
            .child(sys_switch(
                "conn-established",
                tr::only_established(),
                conn.established_only,
                SysFlag::Established,
                cx,
            ))
            .child(sys_switch(
                "conn-loopback",
                tr::exclude_loopback(),
                conn.exclude_loopback,
                SysFlag::Loopback,
                cx,
            )),
    );
    if !cfg!(any(windows, target_os = "linux", target_os = "macos")) {
        return body.child(hint(tr::windows_only(), cx));
    }
    let Some(table) = conn.batch.as_ref() else {
        let text = if let Some(error) = &conn.read_error {
            tr::read_failed(error)
        } else if conn.loading() {
            tr::reading_system().to_owned()
        } else if conn.busy() {
            crate::i18n::rules::waiting_read().to_owned()
        } else {
            tr::not_read().to_owned()
        };
        return body.child(hint(text, cx));
    };
    let view = conn_data::sys_view(
        table,
        conn.established_only,
        conn.exclude_loopback,
        &conn.query(cx),
        0,
        0,
    );
    if view.capped {
        body = body.child(hint(tr::too_many_matches(conn_data::SYS_ROW_LIMIT), cx));
    }
    if view.truncated {
        body = body.child(hint(tr::table_truncated(), cx));
    }
    if view.unknown_owners > 0 {
        body = body.child(hint(tr::unidentifiable(view.unknown_owners), cx));
    }
    if view.total == 0 {
        return body.child(hint(tr::no_system_matches(), cx));
    }
    // Virtual list: each frame materializes only the visible window; picked
    // identity is the table index (`PickedKey::System`), not the row slot.
    let (established, loopback) = (conn.established_only, conn.exclude_loopback);
    let list = uniform_list(
        "conn-sys-list",
        view.total,
        cx.processor(
            move |this: &mut ProxyFilterApp, range: std::ops::Range<usize>, _, cx| {
                let conn = &this.rule_screen.connections;
                let Some(table) = conn.batch.as_ref() else {
                    return Vec::new();
                };
                let window = conn_data::sys_view(
                    table,
                    established,
                    loopback,
                    &conn.query(cx),
                    range.start,
                    range.len(),
                );
                window
                    .rows
                    .iter()
                    .map(|row| {
                        div()
                            .h(PICK_ROW_H)
                            .py(px(2.))
                            .child(sys_pick(this, row, cx))
                            .into_any_element()
                    })
                    .collect::<Vec<_>>()
            },
        ),
    )
    .track_scroll(&conn.scroll)
    .size_full();
    body.child(
        div()
            .relative()
            .w_full()
            .h(pick_list_height(view.total))
            .child(list)
            .vertical_scrollbar(&conn.scroll),
    )
}
#[derive(Clone, Copy)]
enum SysFlag {
    Established,
    Loopback,
}

fn sys_switch(
    id: &'static str,
    label: &'static str,
    checked: bool,
    flag: SysFlag,
    cx: &Context<ProxyFilterApp>,
) -> Div {
    let entity = cx.entity().downgrade();
    h_flex()
        .items_center()
        .gap_2()
        .child(
            Switch::new(id)
                .checked(checked)
                .on_change(move |value, _, cx| {
                    let _ = entity.update(cx, |this, cx| {
                        let conn = &mut this.rule_screen.connections;
                        match flag {
                            SysFlag::Established => conn.established_only = *value,
                            SysFlag::Loopback => conn.exclude_loopback = *value,
                        }
                        conn.scroll = UniformListScrollHandle::new();
                        cx.notify();
                    });
                }),
        )
        .child(hint(label, cx))
}

fn sys_pick(app: &ProxyFilterApp, row: &SysRow, cx: &Context<ProxyFilterApp>) -> Button {
    let a11y = format!(
        "{} · {} · {} · {} · {}",
        row.process_label, row.host_label, row.port_label, row.protocol_label, row.state_label,
    );
    let content = table::line()
        .child(table::flexible().child(table::clipped(row.process_label.clone()).font_medium()))
        .child(table::flexible().child(table::clipped(row.host_label.clone())))
        .child(table::fixed(PORT).child(row.port_label.clone()))
        .child(table::fixed(PROTO).child(row.protocol_label))
        .child(table::fixed(STATE).child(row.state_label));
    pick_button(app, ("conn-sys", row.index), &row.picked, a11y, content, cx)
}

/// One selectable row; the picked terms travel inside the click closure so
/// a later snapshot refresh cannot retarget the choice.
fn pick_button(
    app: &ProxyFilterApp,
    id: impl Into<ElementId>,
    picked: &conn_data::PickedConn,
    a11y: String,
    content: Div,
    cx: &Context<ProxyFilterApp>,
) -> Button {
    let selected = app
        .rule_screen
        .connections
        .selected
        .as_ref()
        .is_some_and(|s| s.key == picked.key);
    let picked = picked.clone();
    Button::new(id)
        .w_full()
        .h(crate::ui::tokens::TABLE_ROW_H)
        .toggled(selected)
        .accessibility_label(a11y)
        .child(content)
        .on_click(cx.listener(move |this, _, _, cx| {
            this.rule_screen.connections.toggle(picked.clone());
            cx.notify();
        }))
}
