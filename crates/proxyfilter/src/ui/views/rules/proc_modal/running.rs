//! Tab 正在运行: every running program with its live rate, ports and adapter.
use super::rows::{self, column, Cell, Layout, Sheet};
use super::select::{filtered_items, format_ports, process_counts, sort_items, ProcSort, Program};
use super::ProcModalState;
use crate::format::{format_bps, format_bytes};
use crate::i18n::rules as rtr;
use crate::i18n::rules::programs as tr;
use crate::ui::widgets::columns;
use crate::ui::widgets::dense_table::{self as dt, Col};
use crate::ui::ProxyFilterApp;
use gpui_kit::component::theme::ActiveTheme;
use gpui_kit::*;
use proxyfilter_engine::AppProcessSnapshot;
use std::borrow::Cow;
use std::rc::Rc;

const LAYOUT: Layout = Layout {
    key: "pick_running",
    columns: &[
        column("program", Col::grow_by(210., 1.5), 0),
        column("path", Col::grow_by(130., 1.1), 1),
        column("traffic", Col::fixed(136.), 3),
        column("ports", Col::fixed(160.), 2),
        column("nic", Col::fixed(96.), 4),
        column("pid", Col::fixed(92.).end(), 5),
    ],
};

/// What the columns need to show `items` whole.
fn natural(sheet: &mut Sheet, items: &[&AppProcessSnapshot], cx: &App) {
    let natural = &mut sheet.natural;
    columns::content(
        natural,
        cx,
        "program",
        items
            .iter()
            .map(|i| Cow::Owned(rows::name_text(&program(i)))),
        rows::NAME_CHROME,
    );
    columns::content(
        natural,
        cx,
        "path",
        items.iter().map(|i| Cow::Borrowed(i.path.as_str())),
        0.,
    );
    columns::content(
        natural,
        cx,
        "ports",
        items.iter().map(|i| Cow::Owned(format_ports(&i.ports))),
        0.,
    );
    columns::content(
        natural,
        cx,
        "nic",
        items.iter().map(|i| Cow::Owned(i.interfaces.join(", "))),
        0.,
    );
}

pub(super) fn program(item: &AppProcessSnapshot) -> Program {
    Program::new(item.name.clone(), item.path.clone())
}

/// The rows as they are on screen: filtered, then in the chosen order.
fn listed<'a>(modal: &'a ProcModalState, query: &str) -> Vec<&'a AppProcessSnapshot> {
    let mut items = filtered_items(&modal.items, query, modal.filter);
    sort_items(&mut items, modal.sort);
    items
}

pub(super) fn visible(modal: &ProcModalState, query: &str) -> Vec<Program> {
    listed(modal, query).into_iter().map(program).collect()
}

/// The rate while data flows, otherwise what has gone through so far.
pub(super) fn rate_cell(item: Option<&AppProcessSnapshot>, cx: &App) -> Cell {
    match item {
        Some(item) if item.total_bps() > 0 => div()
            .truncate()
            .text_color(cx.theme().primary)
            .child(format!(
                "↓{} ↑{}",
                format_bps(item.down_bps),
                format_bps(item.up_bps)
            ))
            .into_any_element(),
        Some(item) if item.total_bytes() > 0 => div()
            .truncate()
            .child(format_bytes(item.total_bytes()))
            .into_any_element(),
        _ => dt::muted(rtr::proc_idle(), cx).into_any_element(),
    }
}

pub(super) fn ports_cell(item: Option<&AppProcessSnapshot>, cx: &App) -> Cell {
    match item.filter(|item| !item.ports.is_empty()) {
        Some(item) => div()
            .truncate()
            .child(format_ports(&item.ports))
            .into_any_element(),
        None => dt::muted("—", cx).into_any_element(),
    }
}

pub(super) fn table(
    app: &ProxyFilterApp,
    modal: &ProcModalState,
    query: &str,
    room: f32,
    cx: &Context<ProxyFilterApp>,
) -> AnyElement {
    let count = filtered_items(&modal.items, query, modal.filter).len();
    if count == 0 {
        return rows::nothing(modal, modal.items.is_empty(), cx);
    }
    let titles = [
        tr::col_program(),
        tr::col_path(),
        rtr::proc_col_rate(),
        rtr::proc_col_ports(),
        rtr::proc_col_nic(),
        "PID",
    ];
    let mut sheet = Sheet::new(LAYOUT, room, &titles, cx);
    natural(&mut sheet, &listed(modal, query), cx);
    let sorted_by = [
        Some(ProcSort::Program),
        Some(ProcSort::Path),
        Some(ProcSort::Traffic),
        None,
        None,
        Some(ProcSort::Pid),
    ];
    for (head, by) in sheet.heads.iter_mut().zip(sorted_by) {
        let Some(by) = by else { continue };
        head.sorted = modal.sort.filter(|(at, _)| *at == by).map(|(_, desc)| desc);
        head.click = Some(Rc::new(move |this: &mut ProxyFilterApp| {
            if let Some(modal) = &mut this.proc_modal {
                modal.sort = ProcSort::click(modal.sort, by);
            }
        }));
        head.sort = Some(Rc::new(move |this: &mut ProxyFilterApp, desc| {
            if let Some(modal) = &mut this.proc_modal {
                modal.sort = desc.map(|desc| (by, desc));
            }
        }));
    }
    rows::table(
        app,
        sheet,
        count,
        &modal.scroll,
        cx,
        |modal, query, range, shown, cx| {
            let items = listed(modal, query);
            let counts = process_counts(&modal.nodes);
            range
                .filter_map(|ix| Some((ix, *items.get(ix)?)))
                .map(|(ix, item)| {
                    let program = program(item);
                    let nics = if item.interfaces.is_empty() {
                        "—".to_owned()
                    } else {
                        item.interfaces.join(", ")
                    };
                    let cells: Vec<Cell> = vec![
                        rows::name_cell(
                            &program,
                            counts
                                .get(&item.name.to_lowercase())
                                .copied()
                                .unwrap_or(item.pids.len()),
                            item.proxy_core.then_some("CORE"),
                            cx,
                        ),
                        rows::path_cell(&item.path, cx),
                        rate_cell(Some(item), cx),
                        ports_cell(Some(item), cx),
                        div().truncate().child(nics).into_any_element(),
                        dt::muted(rows::pid_text(&item.pids), cx).into_any_element(),
                    ];
                    rows::row(
                        modal,
                        ix,
                        &program,
                        item.pids.first().copied(),
                        LAYOUT,
                        shown,
                        cells,
                        cx,
                    )
                })
                .collect()
        },
    )
}
