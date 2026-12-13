//! Row bodies for the connection picker: the read-only recent snapshot and
//! the paged, filtered kernel table. Rows reuse the connections table's
//! column helpers so both surfaces align identically.
use super::conn_data::{self, RecentRow, SysRow};
use crate::ui::{
    components::hint,
    controls::{pager, PAGE_SIZE},
    views::connections::table,
    ProxyFiterApp,
};
use gpui_kit::component::{button::Button, h_flex, switch::Switch, v_flex, Sizable, StyledExt};
use gpui_kit::*;

const PORT: Pixels = px(48.);
const PROTO: Pixels = px(56.);
const STATE: Pixels = px(64.);

pub(super) fn recent_body(app: &ProxyFiterApp, cx: &Context<ProxyFiterApp>) -> Div {
    let conn = &app.rule_screen.connections;
    let rows = conn_data::recent_rows(&app.snapshot.recent_connections, &conn.query(cx));
    let body = v_flex().gap_1();
    if rows.is_empty() {
        let text = if app.snapshot.recent_connections.is_empty() {
            "本次运行还没有连接记录。"
        } else {
            "没有匹配的连接记录。"
        };
        return body.child(hint(text, cx));
    }
    body.children(rows.iter().map(|row| recent_pick(app, row, cx)))
}

fn recent_pick(app: &ProxyFiterApp, row: &RecentRow, cx: &Context<ProxyFiterApp>) -> Button {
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

pub(super) fn system_body(app: &ProxyFiterApp, cx: &Context<ProxyFiterApp>) -> Div {
    let conn = &app.rule_screen.connections;
    let mut body = v_flex().gap_2().child(
        h_flex()
            .gap_3()
            .items_center()
            .flex_wrap()
            .child(sys_switch(
                "conn-established",
                "仅已建立",
                conn.established_only,
                SysFlag::Established,
                cx,
            ))
            .child(sys_switch(
                "conn-loopback",
                "排除回环",
                conn.exclude_loopback,
                SysFlag::Loopback,
                cx,
            )),
    );
    if !cfg!(windows) {
        return body.child(hint("系统连接枚举仅支持 Windows 系统。", cx));
    }
    let Some(table) = conn.batch.as_ref() else {
        let text = if let Some(error) = &conn.read_error {
            format!("读取失败：{error}")
        } else if conn.loading() {
            "正在读取系统连接…".to_owned()
        } else if conn.busy() {
            "等待上次读取结束…".to_owned()
        } else {
            "尚未读取。点击「系统连接」或「重新读取」获取一次内核快照。".to_owned()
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
        body = body.child(hint(
            format!(
                "匹配过多，仅显示前 {} 条；请用搜索缩小范围。",
                conn_data::SYS_ROW_LIMIT
            ),
            cx,
        ));
    }
    if view.truncated {
        body = body.child(hint("系统连接表已被系统截断，列表可能不完整。", cx));
    }
    if view.unknown_owners > 0 {
        body = body.child(hint(
            format!("{} 条连接无法识别所属进程。", view.unknown_owners),
            cx,
        ));
    }
    body = body.child(pager(
        "conn-sys",
        view.total,
        conn.page,
        |app, index| app.rule_screen.connections.page = index,
        cx,
    ));
    if view.rows.is_empty() {
        body = body.child(hint("没有匹配的系统连接。", cx));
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
    cx: &Context<ProxyFiterApp>,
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

fn sys_pick(app: &ProxyFiterApp, row: &SysRow, cx: &Context<ProxyFiterApp>) -> Button {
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
    app: &ProxyFiterApp,
    id: impl Into<ElementId>,
    picked: &conn_data::PickedConn,
    content: Div,
    cx: &Context<ProxyFiterApp>,
) -> Button {
    let selected = app
        .rule_screen
        .connections
        .selected
        .as_ref()
        .is_some_and(|s| s.key == picked.key);
    let picked = picked.clone();
    Button::new(id)
        .small()
        .outline()
        .w_full()
        .toggled(selected)
        .child(content)
        .on_click(cx.listener(move |this, _, _, cx| {
            this.rule_screen.connections.toggle(picked.clone());
            cx.notify();
        }))
}
