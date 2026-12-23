//! Right-click menu of a connection: from an address to the program behind it,
//! and on to every connection and rule of that program.
use super::visible;
use crate::i18n::rules::programs as tr;
use crate::ui::views::rules::proc_modal::{copy_path, reveal, ProcModalTarget, Program, Source};
use crate::ui::widgets::control::menu_item;
use crate::ui::ProxyFilterApp;
use gpui_kit::component::menu::PopupMenu;
use gpui_kit::*;

pub(super) fn build(
    menu: PopupMenu,
    app: &WeakEntity<ProxyFilterApp>,
    name: &str,
    path: &str,
) -> PopupMenu {
    let on = |act: fn(&mut ProxyFilterApp, &str, &mut Window, &mut Context<ProxyFilterApp>),
              value: &str| {
        let app = app.clone();
        let value = value.to_owned();
        move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
            let _ = app.update(cx, |app, cx| act(app, &value, window, cx));
        }
    };
    menu.item(
        menu_item(tr::menu_reveal())
            .disabled(path.is_empty())
            .on_click(on(|_, path, _, cx| reveal(path, cx), path)),
    )
    .item(
        menu_item(tr::menu_copy_path())
            .disabled(path.is_empty())
            .on_click(on(|app, path, _, cx| copy_path(app, path, cx), path)),
    )
    .separator()
    .item(
        menu_item(tr::menu_same_program())
            .disabled(name.is_empty())
            .on_click(on(|app, name, _, cx| tick_program(app, name, cx), name)),
    )
    .item(menu_item(tr::make_rule()).on_click(on(
        |app, _, window, cx| rule_from_ticked(app, window, cx),
        "",
    )))
}

/// Tick every listed connection of one program.
fn tick_program(app: &mut ProxyFilterApp, name: &str, cx: &mut Context<ProxyFilterApp>) {
    let ids: Vec<u64> = visible(app, cx)
        .into_iter()
        .filter(|row| row.process_name.eq_ignore_ascii_case(name))
        .map(|row| row.id)
        .collect();
    app.conn_batch.select_visible(&ids);
    app.sync_conn_hold();
    cx.notify();
}

/// Hand the programs of the ticked connections to the program picker, where
/// more can be added before the rule is made.
pub(super) fn rule_from_ticked(
    app: &mut ProxyFilterApp,
    window: &mut Window,
    cx: &mut Context<ProxyFilterApp>,
) {
    let programs: Vec<Program> = visible(app, cx)
        .into_iter()
        .filter(|row| app.conn_batch.is_selected(row.id))
        .map(|row| Program::new(row.process_name.clone(), row.process_path.clone()))
        .filter(Program::usable)
        .collect();
    if programs.is_empty() {
        app.warn(tr::no_program_ticked());
        cx.notify();
        return;
    }
    app.open_program_picker(
        ProcModalTarget::QuickCreate,
        Source::Running,
        programs,
        window,
        cx,
    );
}
