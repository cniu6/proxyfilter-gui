//! Row bodies for the connection picker: the read-only recent snapshot and
//! the paged, filtered kernel table. Rows reuse the connections table's
//! column helpers so both surfaces align identically.
use super::conn_data::{self, RecentRow, SysRow};
use crate::i18n::rules::pickers as tr;
use crate::ui::{
    components::hint,
    controls::{pager, PAGE_SIZE},
    views::connections::table,
    ProxyFilterApp,
};
use gpui_kit::component::{button::Button, h_flex, switch::Switch, v_flex, StyledExt};
use gpui_kit::*;

const PORT: Pixels = px(48.);
const PROTO: Pixels = px(56.);
const STATE: Pixels = px(64.);

pub(super) fn recent_body(app: &ProxyFilterApp, cx: &Context<ProxyFilterApp>) -> Div {
    let conn = &app.rule_screen.connections;
    let rows = conn_data::recent_rows(&app.snapshot.recent_connections, &conn.query(cx));
    let body = v_flex().gap_1();
    if rows.is_empty() {
        let text = if app.snapshot.recent_connections.is_empty() {
            tr::no_recent()
        } else {
            tr::no_connection_matches()
        };
        return body.child(hint(text, cx));
    }
    body.children(rows.iter().map(|row| recent_pick(app, row, cx)))
}

fn recent_pick(app: &ProxyFilterApp, row: &RecentRow, cx: &Context<ProxyFilterApp>) -> Button {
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
        conn.page * PAGE_SIZE,
        PAGE_SIZE,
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
    body = body.child(pager(
        "conn-sys",
        view.total,
        conn.page,
        |app, index| app.rule_screen.connections.page = index,
        cx,
    ));
    if view.rows.is_empty() {
        body = body.child(hint(tr::no_system_matches(), cx));
    } else {
        body = body.children(view.rows.iter().map(|row| sys_pick(app, row, cx)));
    }
    body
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
                        conn.page = 0;
                        cx.notify();
                    });
                }),
        )
        .child(hint(label, cx))
}

fn sys_pick(app: &ProxyFilterApp, row: &SysRow, cx: &Context<ProxyFilterApp>) -> Button {
    let content = table::line()
        .child(table::flexible().child(table::clipped(row.process_label.clone()).font_medium()))
        .child(table::flexible().child(table::clipped(row.host_label.clone())))
        .child(table::fixed(PORT).child(row.port_label.clone()))
        .child(table::fixed(PROTO).child(row.protocol_label))
        .child(table::fixed(STATE).child(row.state_label));
    pick_button(app, ("conn-sys", row.index), &row.picked, content, cx)
}

/// One selectable row; the picked terms travel inside the click closure so
/// a later snapshot refresh cannot retarget the choice.
fn pick_button(
    app: &ProxyFilterApp,
    id: impl Into<ElementId>,
    picked: &conn_data::PickedConn,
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
        .child(content)
        .on_click(cx.listener(move |this, _, _, cx| {
            this.rule_screen.connections.toggle(picked.clone());
            cx.notify();
        }))
}
