//! Row bodies for the connection picker: the read-only recent snapshot and
//! the virtualized, filtered kernel table, both on `widgets::columns` so their
//! columns can be sized like every other table's.
use super::conn_data::{self, RecentRow, SysRow};
use crate::i18n::connections as conn_tr;
use crate::i18n::rules::list as list_tr;
use crate::i18n::rules::pickers as tr;
use crate::ui::tokens::TABLE_HEADER_H;
use crate::ui::{
    components::hint,
    controls::pick_list_height,
    widgets::{
        columns::{self, Column, Head, Natural, Shown, Table},
        dense_table as dt,
    },
    ProxyFilterApp,
};
use gpui_kit::base::ElementExt;
use gpui_kit::component::{h_flex, switch::Switch, theme::ActiveTheme, v_flex, StyledExt};
use gpui_kit::*;
use std::borrow::Cow;
use std::rc::Rc;

const fn column(key: &'static str, col: dt::Col, drop: u8) -> Column {
    Column { key, col, drop }
}

const RECENT: &str = "pick_recent";
const RECENT_COLUMNS: [Column; 5] = [
    column("process", dt::Col::grow_by(100., 1.), 0),
    column("host", dt::Col::grow_by(120., 1.3), 0),
    column("port", dt::Col::fixed(64.), 2),
    column("proto", dt::Col::fixed(64.), 3),
    column("action", dt::Col::grow_by(130., 1.2), 1),
];

const SYSTEM: &str = "pick_system";
const SYSTEM_COLUMNS: [Column; 5] = [
    column("process", dt::Col::grow_by(100., 1.), 0),
    column("host", dt::Col::grow_by(120., 1.4), 0),
    column("port", dt::Col::fixed(64.), 2),
    column("proto", dt::Col::fixed(64.), 3),
    column("state", dt::Col::fixed(84.), 1),
];

/// The header and the fitted columns of one of the two lists.
struct Sheet {
    table: &'static str,
    shown: Rc<Vec<Shown>>,
    header: Div,
    needed: f32,
    room: f32,
}

/// What the text columns of a list show, one call per column.
type Texts<'a> = Vec<(&'static str, Vec<Cow<'a, str>>)>;

fn sheet(
    app: &ProxyFilterApp,
    table: &'static str,
    all: &[Column],
    titles: &[&'static str],
    texts: Texts,
    cx: &Context<ProxyFilterApp>,
) -> Sheet {
    let mut natural = Natural::new();
    let keys = all.iter().map(|c| c.key);
    columns::titles(&mut natural, cx, keys.zip(titles.iter().copied()));
    for (key, texts) in texts {
        columns::content(&mut natural, cx, key, texts, 0.);
    }
    // Before the first layout, take the editor to be about two thirds wide.
    let guess = f32::from(app.content_w) * 0.66;
    let room = app.desk.room(table, guess) - columns::FRAME - 2.;
    let shown = columns::fit(table, all, &app.desk.tables, room, &natural);
    let named = all
        .iter()
        .zip(titles)
        .map(|(c, title)| (*c, SharedString::from(*title)))
        .collect();
    let layout = Table::new(table, named, &app.desk.tables);
    let heads = shown
        .iter()
        .map(|column| {
            let ix = all.iter().position(|c| c.key == column.key);
            Head::new(titles[ix.unwrap_or(0)])
        })
        .collect();
    let header = columns::band(&layout, &shown, heads, TABLE_HEADER_H, &natural, app, cx);
    Sheet {
        table,
        needed: columns::span(&shown) + columns::FRAME,
        room: room + columns::FRAME,
        shown: Rc::new(shown),
        header,
    }
}

/// The framed table of a list: a bounded viewport of `total` rows.
fn framed(
    app: &ProxyFilterApp,
    sheet: Sheet,
    total: usize,
    body: Div,
    cx: &Context<ProxyFilterApp>,
) -> Div {
    let conn = &app.rule_screen.connections;
    let height = pick_list_height(total) + TABLE_HEADER_H + px(10.);
    dt::frame(cx)
        .flex_none()
        .h(height)
        .min_h(height)
        .child(dt::sideways(
            SharedString::from(sheet.table),
            (sheet.needed, sheet.room),
            &app.desk.across(sheet.table),
            Some(&conn.scroll),
            TABLE_HEADER_H,
            sheet.header,
            body,
        ))
        .on_prepaint(app.desk.record_room(sheet.table))
}

/// Put the cells of `shown`, picked from `all` by key, into a row.
fn fill(
    mut line: Stateful<Div>,
    shown: &[Shown],
    mut cell: impl FnMut(&str) -> AnyElement,
) -> Stateful<Div> {
    for column in shown {
        line = line.child(dt::cell(column.col).child(cell(column.key)));
    }
    line
}

fn text(value: &str) -> AnyElement {
    div()
        .min_w_0()
        .truncate()
        .text_ellipsis_middle()
        .child(value.to_owned())
        .into_any_element()
}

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
    let titles = [
        conn_tr::app(),
        conn_tr::target(),
        list_tr::port(),
        conn_tr::col_protocol(),
        conn_tr::action_rule(),
    ];
    let texts = vec![
        (
            "process",
            rows.iter()
                .map(|r| Cow::Borrowed(r.process_label.as_str()))
                .collect(),
        ),
        (
            "host",
            rows.iter()
                .map(|r| Cow::Borrowed(r.host_label.as_str()))
                .collect(),
        ),
        (
            "action",
            rows.iter()
                .map(|r| Cow::Owned(format!("{} · {}", r.action_label, r.rule_label)))
                .collect(),
        ),
    ];
    let sheet = sheet(app, RECENT, &RECENT_COLUMNS, &titles, texts, cx);
    // Virtual list: bounded viewport matching the system tab; picked identity
    // is the connection record id (`PickedKey::Recent`), never the row slot.
    let shown = sheet.shown.clone();
    let rows_body = dt::rows(
        "conn-recent-list",
        total,
        &conn.scroll,
        cx,
        move |this: &mut ProxyFilterApp, range, _, cx| {
            range
                .filter_map(|i| rows.get(i))
                .map(|row| recent_pick(this, row, &shown, cx))
                .collect()
        },
    );
    body.child(framed(app, sheet, total, rows_body, cx))
}

fn recent_pick(
    app: &ProxyFilterApp,
    row: &RecentRow,
    shown: &[Shown],
    cx: &Context<ProxyFilterApp>,
) -> AnyElement {
    let a11y = format!(
        "{} · {} · {} · {} · {} · {}",
        row.process_label,
        row.host_label,
        row.port_label,
        row.protocol_label,
        row.action_label,
        row.rule_label,
    );
    let line = pick_row(app, ("conn-recent", row.id as usize), &row.picked, a11y, cx);
    fill(line, shown, |key| match key {
        "process" => div()
            .min_w_0()
            .truncate()
            .font_medium()
            .child(row.process_label.clone())
            .into_any_element(),
        "host" => text(&row.host_label),
        "port" => text(&row.port_label),
        "proto" => text(row.protocol_label),
        _ => text(&format!("{} · {}", row.action_label, row.rule_label)),
    })
    .into_any_element()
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
    // Columns are sized to the first screenful of matches.
    let sample = conn_data::sys_view(
        table,
        conn.established_only,
        conn.exclude_loopback,
        &conn.query(cx),
        0,
        200,
    );
    let titles = [
        conn_tr::app(),
        conn_tr::target(),
        list_tr::port(),
        conn_tr::col_protocol(),
        conn_tr::col_state(),
    ];
    let texts = vec![
        (
            "process",
            sample
                .rows
                .iter()
                .map(|r| Cow::Borrowed(r.process_label.as_str()))
                .collect(),
        ),
        (
            "host",
            sample
                .rows
                .iter()
                .map(|r| Cow::Borrowed(r.host_label.as_str()))
                .collect(),
        ),
    ];
    let sheet = sheet(app, SYSTEM, &SYSTEM_COLUMNS, &titles, texts, cx);
    // Virtual list: each frame materializes only the visible window; picked
    // identity is the table index (`PickedKey::System`), not the row slot.
    let (established, loopback) = (conn.established_only, conn.exclude_loopback);
    let shown = sheet.shown.clone();
    let rows_body = dt::rows(
        "conn-sys-list",
        view.total,
        &conn.scroll,
        cx,
        move |this: &mut ProxyFilterApp, range, _, cx| {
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
                .map(|row| sys_pick(this, row, &shown, cx))
                .collect()
        },
    );
    body.child(framed(app, sheet, view.total, rows_body, cx))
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

fn sys_pick(
    app: &ProxyFilterApp,
    row: &SysRow,
    shown: &[Shown],
    cx: &Context<ProxyFilterApp>,
) -> AnyElement {
    let a11y = format!(
        "{} · {} · {} · {} · {}",
        row.process_label, row.host_label, row.port_label, row.protocol_label, row.state_label,
    );
    let line = pick_row(app, ("conn-sys", row.index), &row.picked, a11y, cx);
    fill(line, shown, |key| match key {
        "process" => div()
            .min_w_0()
            .truncate()
            .font_medium()
            .child(row.process_label.clone())
            .into_any_element(),
        "host" => text(&row.host_label),
        "port" => text(&row.port_label),
        "proto" => text(row.protocol_label),
        _ => text(row.state_label),
    })
    .into_any_element()
}

/// One selectable row; the picked terms travel inside the click closure so
/// a later snapshot refresh cannot retarget the choice.
fn pick_row(
    app: &ProxyFilterApp,
    id: impl Into<ElementId>,
    picked: &conn_data::PickedConn,
    a11y: String,
    cx: &Context<ProxyFilterApp>,
) -> Stateful<Div> {
    let selected = app
        .rule_screen
        .connections
        .selected
        .as_ref()
        .is_some_and(|s| s.key == picked.key);
    let picked = picked.clone();
    let primary = cx.theme().primary;
    dt::row(id, selected, false, cx)
        .tab_index(0)
        .role(Role::CheckBox)
        .aria_toggled(if selected {
            Toggled::True
        } else {
            Toggled::False
        })
        .aria_label(a11y)
        .focus_visible(move |style| style.border_1().border_color(primary))
        .cursor_pointer()
        .on_click(cx.listener(move |this, _, _, cx| {
            this.rule_screen.connections.toggle(picked.clone());
            cx.notify();
        }))
}
