//! Right-click menus of the list. An entry about connections means every
//! ticked one when the line clicked is among them, and that line otherwise.
use super::lines::program_key;
use super::picks;
use super::view::Focus;
use super::{display, visible};
use crate::i18n::desk;
use crate::i18n::rules::programs as tr;
use crate::ui::views::rules::proc_modal::{copy_path, reveal};
use crate::ui::widgets::control::menu_item;
use crate::ui::ProxyFilterApp;
use gpui_kit::component::menu::PopupMenu;
use gpui_kit::*;
use proxyfilter_core::ConnectionRecord;

type Act = fn(&mut ProxyFilterApp, &str, &mut Window, &mut Context<ProxyFilterApp>);

/// What a menu needs from its line, so it stays right while the list changes.
#[derive(Clone)]
pub(super) struct Subject {
    name: String,
    path: String,
    key: String,
    target: String,
    /// Set on a program's own line.
    program: Option<bool>,
}

impl Subject {
    pub(super) fn connection(row: &ConnectionRecord) -> Self {
        Self {
            name: row.process_name.clone(),
            path: row.process_path.clone(),
            key: program_key(row),
            target: display::endpoint(&row.dst_host, row.dst_port),
            program: None,
        }
    }

    pub(super) fn program(row: &ConnectionRecord, open: bool) -> Self {
        Self {
            program: Some(open),
            ..Self::connection(row)
        }
    }
}

/// A right click moves the focus here and holds the list still for the menu.
pub(super) fn opened(app: &mut ProxyFilterApp, focus: Focus) {
    if app.conn_view.focus.is_none() {
        app.conn_view.menu_focus = true;
    }
    app.conn_view.focus = Some(focus);
    app.conn_view.menu_open = true;
    *app.conn_view.menu.borrow_mut() = None;
    app.sync_conn_hold();
}

pub(super) fn build(
    menu: PopupMenu,
    app: &WeakEntity<ProxyFilterApp>,
    subject: &Subject,
) -> PopupMenu {
    let on = |act: Act, value: &str| {
        let app = app.clone();
        let value = value.to_owned();
        move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
            let _ = app.update(cx, |app, cx| {
                app.conn_view.menu_open = false;
                act(app, &value, window, cx);
                app.sync_conn_hold();
                cx.notify();
            });
        }
    };
    let Subject {
        name,
        path,
        key,
        target,
        program,
    } = subject;
    let menu = match program {
        Some(open) => menu
            .item(
                menu_item(if *open { desk::fold() } else { desk::unfold() })
                    .on_click(on(|app, key, _, _| picks::fold(app, key), key)),
            )
            .item(
                menu_item(desk::tick_group())
                    .on_click(on(|app, key, _, cx| picks::tick_program(app, key, cx), key)),
            ),
        None => menu
            .item(
                menu_item(desk::show_details())
                    .on_click(on(|app, _, _, _| app.set_details(true), "")),
            )
            .item(menu_item(desk::copy_target()).on_click(on(
                |_, target, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(target.to_owned()));
                },
                target,
            )))
            .item(
                menu_item(desk::copy_details())
                    .on_click(on(|app, _, _, cx| picks::copy_details(app, cx), "")),
            ),
    };
    let menu = menu
        .separator()
        .item(
            menu_item(desk::search_same())
                .disabled(name.is_empty())
                .on_click(on(
                    |app, name, window, cx| {
                        app.conn_search.set_text(name, window, cx);
                    },
                    name,
                )),
        )
        .item(
            menu_item(tr::menu_reveal())
                .disabled(path.is_empty())
                .on_click(on(|_, path, _, cx| reveal(path, cx), path)),
        )
        .item(
            menu_item(tr::menu_copy_path())
                .disabled(path.is_empty())
                .on_click(on(|app, path, _, cx| copy_path(app, path, cx), path)),
        )
        .separator();
    let menu = if program.is_none() {
        menu.item(
            menu_item(tr::menu_same_program())
                .disabled(name.is_empty())
                .on_click(on(|app, key, _, cx| tick_same(app, key, cx), key)),
        )
    } else {
        menu
    };
    menu.item(menu_item(tr::make_rule()).on_click(on(
        |app, _, window, cx| picks::make_rule(app, true, window, cx),
        "",
    )))
}

/// Tick every listed connection of one program.
fn tick_same(app: &mut ProxyFilterApp, key: &str, cx: &mut Context<ProxyFilterApp>) {
    let ids: Vec<u64> = visible(app, cx)
        .into_iter()
        .filter(|row| program_key(row) == key)
        .map(|row| row.id)
        .collect();
    app.conn_batch.select_visible(&ids);
    app.sync_conn_hold();
}
