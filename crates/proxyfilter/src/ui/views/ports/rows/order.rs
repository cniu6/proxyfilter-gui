//! Move a selected block by stable identity, with the same result for keyboard and drag.
use super::*;
use crate::ui::widgets::reorder::{self, Step};
use std::collections::BTreeSet;

/// Payload carried by row drag-and-drop.
#[derive(Clone)]
struct DragPort {
    revision: u64,
    index: usize,
    id: String,
    name: String,
    picked: bool,
}

/// Drag image: the shared reorder preview, one line for each port that moves.
struct DraggedPort {
    names: Vec<String>,
}

impl Render for DraggedPort {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        reorder::preview_names(&self.names, cx)
    }
}

/// The names a drag of `grabbed` carries: the whole selection, in list order,
/// when the grabbed port is part of it, as `move_block` moves them.
fn carried(app: &ProxyFilterApp, grabbed: &DragPort) -> Vec<String> {
    let selected = &app.ports.selected;
    if !selected.contains(&grabbed.id) {
        return vec![grabbed.name.clone()];
    }
    let cfg = app.core.config.read();
    cfg.proxy_ports
        .iter()
        .filter(|port| selected.contains(&port.id))
        .map(|port| port.name.clone())
        .collect()
}

/// Move a port one slot up or down: the keyboard path (focused row plus
/// Ctrl+Up/Down) that gives the same result as dragging.
pub(super) fn reorder_by(
    this: &mut ProxyFilterApp,
    id: &str,
    dir: Step,
    window: &mut Window,
    cx: &mut Context<ProxyFilterApp>,
) {
    let (_, cfg) = this.core.config_snapshot();
    let ids = cfg
        .proxy_ports
        .iter()
        .map(|p| p.id.clone())
        .collect::<Vec<_>>();
    let Some(pos) = ids.iter().position(|x| x == id) else {
        return;
    };
    let selected = &this.ports.selected;
    let moving =
        |entry: &String| entry == id || (selected.contains(id) && selected.contains(entry));
    let target = match dir {
        Step::Up => ids[..pos].iter().rev().find(|entry| !moving(entry)),
        Step::Down => ids[pos + 1..].iter().find(|entry| !moving(entry)),
    };
    let Some(target) = target.cloned() else {
        return;
    };
    reorder_to(this, id, &target, window, cx);
}

/// Drag-and-drop reordering bound to the stable id.
pub(super) fn attach_drag(
    row: Stateful<Div>,
    port: &ProxyPort,
    index: usize,
    revision: u64,
    selected: bool,
    cx: &Context<ProxyFilterApp>,
) -> Stateful<Div> {
    let payload = DragPort {
        revision,
        index,
        id: port.id.clone(),
        name: port.name.clone(),
        picked: selected,
    };
    let target = port.id.clone();
    let app = cx.entity();
    let over_target = target.clone();
    let top_target = target.clone();
    let row = row
        .on_drag(payload, move |drag, _, _, cx| {
            let names = carried(app.read(cx), drag);
            cx.new(|_| DraggedPort { names })
        })
        .drag_over::<DragPort>(move |style, dragged, _, cx| {
            if dragged.picked && selected {
                return style;
            }
            reorder::drop_style(style, dragged.index, index, cx)
        })
        .on_drop::<DragPort>(cx.listener(move |this, dragged: &DragPort, window, cx| {
            if dragged.revision == this.core.config_revision()
                && this.active_tab == crate::ui::NavTab::Ports
            {
                drop_on(this, &dragged.id, &target, false, window, cx);
            }
        }));
    reorder::drop_zones::<DragPort>(
        row,
        index == 0,
        move |dragged| {
            let lands = dragged.id != over_target && !(dragged.picked && selected);
            lands.then_some(reorder::Line::Below)
        },
        cx.listener(move |this, dragged: &DragPort, window, cx| {
            if dragged.revision == this.core.config_revision()
                && this.active_tab == crate::ui::NavTab::Ports
            {
                drop_on(this, &dragged.id, &top_target, true, window, cx);
            }
        }),
    )
}

/// Drop the dragged port, or the selection it belongs to, right below
/// `target`, or at the front when `top`.
fn drop_on(
    this: &mut ProxyFilterApp,
    dragged: &str,
    target: &str,
    top: bool,
    window: &mut Window,
    cx: &mut Context<ProxyFilterApp>,
) {
    let (_, cfg) = this.core.config_snapshot();
    let mut ids: Vec<String> = cfg.proxy_ports.iter().map(|p| p.id.clone()).collect();
    let selected = &this.ports.selected;
    let moving =
        |id: &String| id == dragged || (selected.contains(dragged) && selected.contains(id));
    let Some(to) = ids.iter().position(|id| id == target) else {
        return;
    };
    if !top && moving(&ids[to]) {
        return;
    }
    let gap = if top { 0 } else { to + 1 };
    if reorder::move_into_gap(&mut ids, moving, gap) {
        commit_order(this, cfg, &ids, window, cx);
    }
}

fn reorder_to(
    this: &mut ProxyFilterApp,
    dragged: &str,
    target: &str,
    window: &mut Window,
    cx: &mut Context<ProxyFilterApp>,
) {
    let (_, cfg) = this.core.config_snapshot();
    let mut ids: Vec<String> = cfg.proxy_ports.iter().map(|p| p.id.clone()).collect();
    if move_block(&mut ids, &this.ports.selected, dragged, target) {
        commit_order(this, cfg, &ids, window, cx);
    }
}

fn commit_order(
    this: &mut ProxyFilterApp,
    mut cfg: proxyfilter_core::AppConfig,
    ids: &[String],
    window: &mut Window,
    cx: &mut Context<ProxyFilterApp>,
) {
    cfg.proxy_ports
        .sort_by_key(|p| ids.iter().position(|x| x == &p.id).unwrap_or(usize::MAX));
    this.change_config(
        tr::reordered(),
        window,
        cx,
        move |c| c.proxy_ports = cfg.proxy_ports.clone(),
        |_, _, _| {},
    );
}

/// Pure order helper: move `from` to `to` while preserving every other id.
pub(super) fn move_id(ids: &mut Vec<String>, from: &str, to: &str) -> bool {
    let Some(src) = ids.iter().position(|x| x == from) else {
        return false;
    };
    let Some(dst) = ids.iter().position(|x| x == to) else {
        return false;
    };
    if src == dst {
        return false;
    }
    let moved = ids.remove(src);
    ids.insert(dst, moved);
    true
}

pub(super) fn move_block(
    ids: &mut Vec<String>,
    selected: &BTreeSet<String>,
    from: &str,
    to: &str,
) -> bool {
    if !selected.contains(from) || selected.len() < 2 {
        return move_id(ids, from, to);
    }
    if selected.contains(to) {
        return false;
    }
    let Some(source) = ids.iter().position(|id| id == from) else {
        return false;
    };
    let Some(target) = ids.iter().position(|id| id == to) else {
        return false;
    };
    let before = ids[..target]
        .iter()
        .filter(|id| !selected.contains(*id))
        .count();
    let at = before + usize::from(source < target);
    let block: Vec<_> = ids
        .iter()
        .filter(|id| selected.contains(*id))
        .cloned()
        .collect();
    ids.retain(|id| !selected.contains(id));
    ids.splice(at..at, block);
    true
}
