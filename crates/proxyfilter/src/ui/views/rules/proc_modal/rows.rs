//! The table shape, cells and right-click menu every tab shares.
use super::select::{folder_of, Program};
use super::{window, ProcModalState, Source};
use crate::i18n::rules::programs as tr;
use crate::ui::tokens::TABLE_HEADER_H;
use crate::ui::views::connections::table::{count_pill, tick_box};
use crate::ui::widgets::columns::{self, Column, Head, Natural, Shown};
use crate::ui::widgets::dense_table::{self as dt, Col};
use crate::ui::widgets::pill::{tag_pill, TagTone};
use crate::ui::{app_icons, app_names, ProxyFilterApp};
use gpui_kit::component::{h_flex, menu::ContextMenuExt, theme::ActiveTheme, StyledExt};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::ops::Range;
use std::path::PathBuf;
use std::rc::Rc;

pub(super) type Cell = AnyElement;

type RenderRows =
    fn(&ProcModalState, &str, Range<usize>, &[Shown], &Context<ProxyFilterApp>) -> Vec<AnyElement>;

type MenuAction = fn(&mut ProxyFilterApp, &Program, u32, &mut Window, &mut Context<ProxyFilterApp>);

/// One tab's table: its name in the preferences file and its columns.
#[derive(Clone, Copy)]
pub(super) struct Layout {
    pub key: &'static str,
    pub columns: &'static [Column],
}

pub(super) const fn column(key: &'static str, col: Col, drop: u8) -> Column {
    Column { key, col, drop }
}

/// Everything the header and the columns of one tab need.
pub(super) struct Sheet {
    pub layout: Layout,
    /// The width the table has inside the dialog.
    pub room: f32,
    /// One per column of the layout, in the same order.
    pub heads: Vec<Head>,
    /// What the columns need to show their content whole.
    pub natural: Natural,
}

impl Sheet {
    pub(super) fn new(layout: Layout, room: f32, titles: &[&'static str], cx: &App) -> Self {
        let mut natural = Natural::new();
        let keys = layout.columns.iter().map(|c| c.key);
        columns::titles(&mut natural, cx, keys.zip(titles.iter().copied()));
        Self {
            layout,
            room,
            heads: titles.iter().map(|title| Head::new(*title)).collect(),
            natural,
        }
    }
}

pub(super) fn table(
    app: &ProxyFilterApp,
    sheet: Sheet,
    count: usize,
    scroll: &UniformListScrollHandle,
    cx: &Context<ProxyFilterApp>,
    render: RenderRows,
) -> AnyElement {
    let Sheet {
        layout,
        room,
        heads,
        natural,
    } = sheet;
    let shown = Rc::new(columns::fit(
        layout.key,
        layout.columns,
        &app.desk.tables,
        room,
        &natural,
    ));
    let all = layout
        .columns
        .iter()
        .zip(&heads)
        .map(|(c, head)| (*c, head.title.clone()))
        .collect();
    let menu = columns::Table::new(layout.key, all, &app.desk.tables);
    let mut heads: Vec<Option<Head>> = heads.into_iter().map(Some).collect();
    let heads = shown
        .iter()
        .filter_map(|column| {
            let ix = layout.columns.iter().position(|c| c.key == column.key)?;
            heads[ix].take()
        })
        .collect();
    let header = columns::band(&menu, &shown, heads, TABLE_HEADER_H, &natural, app, cx);
    let sizes = (
        columns::span(&shown) + columns::FRAME,
        room + columns::FRAME,
    );
    let body = dt::rows(
        "program-rows",
        count,
        scroll,
        cx,
        move |this: &mut ProxyFilterApp, range, _, cx| {
            this.proc_modal.as_ref().map_or_else(Vec::new, |modal| {
                render(modal, &modal.query(cx), range, &shown, cx)
            })
        },
    );
    dt::frame(cx)
        .child(dt::sideways(
            SharedString::from(layout.key),
            sizes,
            &app.desk.across(layout.key),
            Some(scroll),
            TABLE_HEADER_H,
            header,
            body,
        ))
        .into_any_element()
}

/// Shown instead of rows: still reading, nothing there, or nothing matching.
pub(super) fn nothing(modal: &ProcModalState, none_at_all: bool, cx: &App) -> AnyElement {
    let (title, detail) = if modal.loading {
        (crate::i18n::rules::proc_snapshot_wait(), "")
    } else if none_at_all {
        (crate::i18n::rules::no_processes(), "")
    } else {
        (tr::no_match(), tr::no_match_detail())
    };
    dt::frame(cx)
        .child(dt::empty(title, detail, None, cx))
        .into_any_element()
}

/// What the program's name cell says, to size its column.
pub(super) fn name_text(program: &Program) -> String {
    match app_names::friendly(&program.path) {
        Some(friendly) => format!("{friendly}  {}", program.name),
        None => program.name.clone(),
    }
}

/// The tick box, the icon and the process count beside a program's name.
pub(super) const NAME_CHROME: f32 = 62.;

/// The program as people know it, the file a rule will match in grey beside
/// it, and how many processes of it run.
pub(super) fn name_cell(
    program: &Program,
    processes: usize,
    tag: Option<&'static str>,
    cx: &App,
) -> Cell {
    let unknown = program.name.is_empty();
    let name = if unknown {
        crate::i18n::rule_editor::unknown_process().to_owned()
    } else {
        program.name.clone()
    };
    let count = (processes > 1).then(|| count_pill(processes, cx));
    h_flex()
        .min_w_0()
        .items_center()
        .gap_1p5()
        .child(app_icons::app_icon(&program.path, &program.name, 16., cx))
        .map(|cell| match app_names::friendly(&program.path) {
            Some(friendly) => cell
                .child(app_names::name_span(friendly.to_string()).font_medium())
                .children(count)
                .child(app_names::file_tag(&program.name, cx)),
            None => cell
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .font_medium()
                        .when(unknown, |d| d.text_color(cx.theme().muted_foreground))
                        .child(name),
                )
                .children(count),
        })
        .children(tag.map(|tag| {
            div()
                .flex_shrink_0()
                .child(tag_pill(tag, TagTone::Warning, cx))
        }))
        .into_any_element()
}

/// A path keeps its beginning and its end; the middle gives way first.
pub(super) fn path_cell(path: &str, cx: &App) -> Cell {
    let text = if path.is_empty() { "—" } else { path };
    dt::muted(text.to_owned(), cx)
        .text_ellipsis_middle()
        .into_any_element()
}

pub(super) fn pid_text(pids: &[u32]) -> String {
    match pids {
        [] | [0] => "—".to_owned(),
        [first, ..] => first.to_string(),
    }
}

/// One tickable program row. `pid` lets the menu look up its related processes.
#[allow(clippy::too_many_arguments)]
pub(super) fn row(
    modal: &ProcModalState,
    index: usize,
    program: &Program,
    pid: Option<u32>,
    layout: Layout,
    shown: &[Shown],
    cells: Vec<Cell>,
    cx: &Context<ProxyFilterApp>,
) -> AnyElement {
    let usable = program.usable();
    let ticked = usable && modal.ticks.has(program);
    let click_program = program.clone();
    row_shell(
        index,
        program,
        pid,
        usable,
        ticked,
        layout,
        shown,
        cells,
        cx.listener(move |this, event: &ClickEvent, _, cx| {
            if let Some(modal) = &mut this.proc_modal {
                let visible = modal.visible(cx);
                modal
                    .ticks
                    .click(&click_program, event.modifiers().shift, &visible);
            }
            cx.notify();
        }),
        cx,
    )
}

/// One tickable connection row (selectable even when the owning process name
/// is unknown, so host/port rules can still be picked).
#[allow(clippy::too_many_arguments)]
pub(super) fn conn_row(
    modal: &ProcModalState,
    index: usize,
    pick: &super::ConnPick,
    pid: Option<u32>,
    layout: Layout,
    shown: &[Shown],
    cells: Vec<Cell>,
    cx: &Context<ProxyFilterApp>,
) -> AnyElement {
    let ticked = modal.has_conn(&pick.key);
    let click_pick = pick.clone();
    row_shell(
        index,
        &pick.program,
        pid,
        true,
        ticked,
        layout,
        shown,
        cells,
        cx.listener(move |this, event: &ClickEvent, _, cx| {
            if let Some(modal) = &mut this.proc_modal {
                let visible = modal.visible_conns(cx);
                modal.click_conn(&click_pick, event.modifiers().shift, &visible);
            }
            cx.notify();
        }),
        cx,
    )
}

#[allow(clippy::too_many_arguments)]
fn row_shell(
    index: usize,
    program: &Program,
    pid: Option<u32>,
    usable: bool,
    ticked: bool,
    layout: Layout,
    shown: &[Shown],
    cells: Vec<Cell>,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    cx: &Context<ProxyFilterApp>,
) -> AnyElement {
    let theme = cx.theme();
    let mut line = dt::row(("program-row", index), ticked, !usable, cx)
        .tab_index(0)
        .role(Role::CheckBox)
        .aria_label(format!("{} · {}", program.name, program.path))
        .aria_toggled(if ticked {
            Toggled::True
        } else {
            Toggled::False
        })
        .focus_visible(|style| style.border_1().border_color(theme.primary))
        .when(usable, |line| line.cursor_pointer().on_click(on_click));
    let mut cells: Vec<Option<Cell>> = cells.into_iter().map(Some).collect();
    for column in shown {
        let Some(ix) = layout.columns.iter().position(|c| c.key == column.key) else {
            continue;
        };
        let Some(cell) = cells.get_mut(ix).and_then(Option::take) else {
            continue;
        };
        let cell = if ix == 0 {
            h_flex()
                .min_w_0()
                .items_center()
                .gap_1p5()
                .child(tick_box(ticked, cx))
                .child(cell)
                .into_any_element()
        } else {
            cell
        };
        line = line.child(dt::cell(column.col).child(cell));
    }
    let weak = cx.weak_entity();
    let program = program.clone();
    let pid = pid.filter(|pid| *pid != 0);
    line.context_menu(move |menu, _, _| {
        let has_path = !program.path.is_empty();
        let on = |act: MenuAction| {
            let weak = weak.clone();
            let program = program.clone();
            move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
                let _ = weak.update(cx, |app, cx| {
                    act(app, &program, pid.unwrap_or(0), window, cx)
                });
            }
        };
        use crate::ui::widgets::control::menu_item_icon;
        use gpui_kit::assets::IconName as AssetIcon;
        menu.item(
            menu_item_icon(AssetIcon::FolderOpen, tr::menu_reveal())
                .disabled(!has_path)
                .on_click(on(|_, program, _, _, cx| reveal(&program.path, cx))),
        )
        .item(
            menu_item_icon(AssetIcon::Copy, tr::menu_copy_path())
                .disabled(!has_path)
                .on_click(on(|app, program, _, _, cx| {
                    copy_path(app, &program.path, cx)
                })),
        )
        .separator()
        .item(
            menu_item_icon(AssetIcon::GitBranch, tr::menu_family())
                .disabled(pid.is_none())
                .on_click(on(|app, _, pid, window, cx| {
                    window::show_family(app, pid, None, window, cx);
                })),
        )
        .item(
            menu_item_icon(AssetIcon::Layers, tr::menu_same_folder())
                .disabled(!has_path)
                .on_click(on(|app, program, _, _, cx| tick_folder(app, program, cx))),
        )
    })
    .into_any_element()
}

/// Tick every listed program that lives in the same folder as `program`.
fn tick_folder(app: &mut ProxyFilterApp, program: &Program, cx: &mut Context<ProxyFilterApp>) {
    let Some(modal) = &mut app.proc_modal else {
        return;
    };
    let folder = folder_of(&program.path);
    let mut listed = modal.visible(cx);
    if modal.source != Source::Folder {
        // The folder may hold running programs the current filter hides.
        listed.extend(modal.items.iter().map(super::running::program));
    }
    for other in listed {
        if folder_of(&other.path) == folder {
            modal.ticks.add(other);
        }
    }
    cx.notify();
}

/// Open the file manager with the program's file selected.
pub(in crate::ui) fn reveal(path: &str, cx: &mut Context<ProxyFilterApp>) {
    let path = PathBuf::from(path);
    let task = cx
        .background_executor()
        .spawn(async move { crate::system::reveal::reveal_file(&path) });
    cx.spawn(async move |weak, cx| {
        if task.await.is_err() {
            let _ = weak.update(cx, |app, cx| {
                app.error(tr::reveal_failed());
                cx.notify();
            });
        }
    })
    .detach();
}

pub(in crate::ui) fn copy_path(
    app: &mut ProxyFilterApp,
    path: &str,
    cx: &mut Context<ProxyFilterApp>,
) {
    cx.write_to_clipboard(ClipboardItem::new_string(path.to_owned()));
    app.message(tr::path_copied());
    cx.notify();
}

#[cfg(test)]
mod tests {
    #[::core::prelude::v1::test]
    fn several_processes_show_the_first_pid_and_their_number() {
        assert_eq!(super::pid_text(&[]), "—");
        assert_eq!(super::pid_text(&[0]), "—");
        assert_eq!(super::pid_text(&[7]), "7");
        assert_eq!(super::pid_text(&[7, 8, 9]), "7");
    }
}
