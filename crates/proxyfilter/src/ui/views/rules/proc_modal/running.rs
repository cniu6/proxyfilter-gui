//! Tab 正在运行: every running program with its live rate, ports and adapter.
use super::rows::{self, Cell};
use super::select::{filtered_items, format_ports, Program};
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
    Col::grow_by(170., 1.),
    Col::grow_by(150., 1.3),
    Col::fixed(136.),
    Col::fixed(160.),
    Col::fixed(96.),
    Col::fixed(92.).end(),
];

pub(super) fn program(item: &AppProcessSnapshot) -> Program {
    Program::new(item.name.clone(), item.path.clone())
}

pub(super) fn visible(modal: &ProcModalState, query: &str) -> Vec<Program> {
    filtered_items(&modal.items, query, modal.filter)
        .into_iter()
        .map(program)
        .collect()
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
    let labels = [
        tr::col_program(),
        tr::col_path(),
        rtr::proc_col_rate(),
        rtr::proc_col_ports(),
        rtr::proc_col_nic(),
        "PID",
    ];
    rows::table(
        &COLS,
        labels.map(dt::label).into(),
        count,
        &modal.scroll,
        cx,
        |modal, query, range, cx| {
            let items = filtered_items(&modal.items, query, modal.filter);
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
                        rows::name_cell(&program, item.proxy_core.then_some("CORE"), cx),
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
