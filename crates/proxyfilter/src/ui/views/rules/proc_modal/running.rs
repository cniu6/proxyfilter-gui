//! Tab 正在运行: every running program with its live rate, ports and adapter.
use super::rows::{self, Cell};
use super::select::{filtered_items, format_ports, process_counts, sort_items, ProcSort, Program};
use super::ProcModalState;
use crate::format::{format_bps, format_bytes};
use crate::i18n::rules as rtr;
use crate::i18n::rules::programs as tr;
use crate::ui::widgets::dense_table::{self as dt, Col};
use crate::ui::ProxyFilterApp;
use gpui_kit::component::theme::ActiveTheme;
use gpui_kit::*;
use proxyfilter_engine::AppProcessSnapshot;

const COLS: [Col; 6] = [
    Col::grow_by(210., 1.5),
    Col::grow_by(130., 1.1),
    Col::fixed(136.),
    Col::fixed(160.),
    Col::fixed(96.),
    Col::fixed(92.).end(),
];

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
    modal: &ProcModalState,
    query: &str,
    cx: &Context<ProxyFilterApp>,
) -> AnyElement {
    let count = filtered_items(&modal.items, query, modal.filter).len();
    if count == 0 {
        return rows::nothing(modal, modal.items.is_empty(), cx);
    }
    let sorts = |column: ProcSort, text: &'static str| {
        dt::sort_label(
            ("program-sort", column as usize),
            text,
            modal.sort.is_some_and(|(at, _)| at == column),
            modal.sort.is_some_and(|(_, desc)| desc),
            cx.listener(move |this, _, _, cx| {
                if let Some(modal) = &mut this.proc_modal {
                    modal.sort = ProcSort::click(modal.sort, column);
                }
                cx.notify();
            }),
            cx,
        )
    };
    let labels = vec![
        sorts(ProcSort::Program, tr::col_program()),
        sorts(ProcSort::Path, tr::col_path()),
        sorts(ProcSort::Traffic, rtr::proc_col_rate()),
        dt::label(rtr::proc_col_ports()),
        dt::label(rtr::proc_col_nic()),
        sorts(ProcSort::Pid, "PID"),
    ];
    rows::table(
        &COLS,
        labels,
        count,
        &modal.scroll,
        cx,
        |modal, query, range, cx| {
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
                        &COLS,
                        cells,
                        cx,
                    )
                })
                .collect()
        },
    )
}
