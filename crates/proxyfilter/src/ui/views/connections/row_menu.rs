//! Right-click menus of the list. An entry about connections means every
//! ticked one when the line clicked is among them, and that line otherwise.
use super::lines::program_key;
use super::picks;
use super::view::Focus;
use super::{display, visible};
use crate::i18n::desk;
use crate::i18n::rules::programs as tr;
use crate::ui::views::rules::proc_modal::{copy_path, reveal};
#[cfg(not(target_arch = "wasm32"))]
use crate::ui::widgets::control::menu_item_danger;
use crate::ui::widgets::control::menu_item_icon;
use crate::ui::ProxyFilterApp;
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::menu::PopupMenu;
use gpui_kit::*;
use proxyfilter_core::{ConnectionRecord, ConnectionState};
#[cfg(not(target_arch = "wasm32"))]
use proxyfilter_engine::process_control;

type Act = fn(&mut ProxyFilterApp, &Subject, &mut Window, &mut Context<ProxyFilterApp>);

/// What a menu needs from its line, so it stays right while the list changes.
#[derive(Clone)]
pub(super) struct Subject {
    id: u64,
    pid: u32,
    active: bool,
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
            id: row.id,
            pid: row.pid,
            active: row.state == ConnectionState::Active,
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
    let on = |act: Act, subject: &Subject| {
        let app = app.clone();
        let subject = subject.clone();
        move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
            let _ = app.update(cx, |app, cx| {
                app.conn_view.menu_open = false;
                act(app, &subject, window, cx);
                app.sync_conn_hold();
                cx.notify();
            });
        }
    };
    #[cfg(not(target_arch = "wasm32"))]
    let can_stop = process_control::stop_blocker(subject.pid, &subject.name).is_none();
    #[cfg(not(target_arch = "wasm32"))]
    let can_restart =
        process_control::restart_blocker(subject.pid, &subject.name, &subject.path).is_none();
    let menu = match subject.program {
        Some(open) => menu
            .item(
                menu_item_icon(
                    if open {
                        AssetIcon::FoldVertical
                    } else {
                        AssetIcon::UnfoldVertical
                    },
                    if open { desk::fold() } else { desk::unfold() },
                )
                .on_click(on(|app, s, _, _| picks::fold(app, &s.key), subject)),
            )
            .item(
                menu_item_icon(AssetIcon::Check, desk::tick_group()).on_click(on(
                    |app, s, _, cx| picks::tick_program(app, &s.key, cx),
                    subject,
                )),
            ),
        None => menu
            .item(
                menu_item_icon(AssetIcon::PanelRight, desk::show_details())
                    .on_click(on(|app, _, _, _| app.set_details(true), subject)),
            )
            .item(
                menu_item_icon(AssetIcon::Copy, desk::copy_target()).on_click(on(
                    |_, s, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(s.target.clone()));
                    },
                    subject,
                )),
            )
            .item(
                menu_item_icon(AssetIcon::FileText, desk::copy_details())
                    .on_click(on(|app, _, _, cx| picks::copy_details(app, cx), subject)),
            ),
    };
    let menu = menu.separator().item(
        menu_item_icon(AssetIcon::PlugZap, desk::disconnect_conn())
            .disabled(subject.program.is_none() && !subject.active)
            .on_click(on(
                |app, s, _, cx| {
                    if s.program.is_some() {
                        picks::disconnect_program(app, &s.key, cx);
                    } else if app.conn_batch.is_selected(s.id) {
                        picks::disconnect_picks(app, true, cx);
                    } else {
                        picks::disconnect_one(app, s.id, cx);
                    }
                },
                subject,
            )),
    );
    #[cfg(not(target_arch = "wasm32"))]
    let menu = menu
        .item(
            menu_item_icon(AssetIcon::RefreshCw, desk::restart_process())
                .disabled(!can_restart)
                .on_click(on(
                    |app, s, _, cx| {
                        picks::request_process_action(
                            app,
                            s.pid,
                            s.name.clone(),
                            s.path.clone(),
                            true,
                            cx,
                        );
                    },
                    subject,
                )),
        )
        .item(
            menu_item_danger(AssetIcon::Power, desk::stop_process())
                .disabled(!can_stop)
                .on_click(on(
                    |app, s, _, cx| {
                        picks::request_process_action(
                            app,
                            s.pid,
                            s.name.clone(),
                            s.path.clone(),
                            false,
                            cx,
                        );
                    },
                    subject,
                )),
        );
    let menu = menu
        .separator()
        .item(
            menu_item_icon(AssetIcon::Search, desk::search_same())
                .disabled(subject.name.is_empty())
                .on_click(on(
                    |app, s, window, cx| {
                        app.conn_search.set_text(&s.name, window, cx);
                    },
                    subject,
                )),
        )
        .item(
            menu_item_icon(AssetIcon::FolderOpen, tr::menu_reveal())
                .disabled(subject.path.is_empty())
                .on_click(on(|_, s, _, cx| reveal(&s.path, cx), subject)),
        )
        .item(
            menu_item_icon(AssetIcon::Copy, tr::menu_copy_path())
                .disabled(subject.path.is_empty())
                .on_click(on(|app, s, _, cx| copy_path(app, &s.path, cx), subject)),
        )
        .separator();
    let menu = if subject.program.is_none() {
        menu.item(
            menu_item_icon(AssetIcon::Layers, tr::menu_same_program())
                .disabled(subject.name.is_empty())
                .on_click(on(|app, s, _, cx| tick_same(app, &s.key, cx), subject)),
        )
    } else {
        menu
    };
    menu.item(
        menu_item_icon(AssetIcon::Split, tr::make_rule()).on_click(on(
            |app, _, window, cx| picks::make_rule(app, true, window, cx),
            subject,
        )),
    )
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
