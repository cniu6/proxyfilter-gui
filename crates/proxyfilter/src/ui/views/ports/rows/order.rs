//! Move a selected block by stable identity, with the same result for keyboard and drag.
use super::*;
use std::collections::BTreeSet;
/// Direction for keyboard-based reordering (alternative to drag-and-drop).
#[derive(Clone, Copy)]
pub(super) enum MoveDir {
    Up,
    Down,
}

/// Payload carried by row drag-and-drop.
#[derive(Clone)]
struct DragPort {
    revision: u64,
    id: String,
    name: String,
}

/// Minimal drag image so the UI stays responsive.
struct DraggedPort {
    name: String,
}

impl Render for DraggedPort {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .rounded(crate::ui::tokens::ROW_RADIUS)
            .bg(cx.theme().popover.opacity(0.96))
            .border_1()
            .border_color(cx.theme().primary)
            .px_3()
            .py_1()
            .child(self.name.clone())
    }
}

/// Move a port one slot up or down (keyboard alternative to dragging).
pub(super) fn reorder_by(
    this: &mut ProxyFilterApp,
    id: &str,
    dir: MoveDir,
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
        MoveDir::Up => ids[..pos].iter().rev().find(|entry| !moving(entry)),
        MoveDir::Down => ids[pos + 1..].iter().find(|entry| !moving(entry)),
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
    revision: u64,
    cx: &Context<ProxyFilterApp>,
) -> Stateful<Div> {
    let payload = DragPort {
        revision,
        id: port.id.clone(),
        name: port.name.clone(),
    };
    let target = port.id.clone();
    row.on_drag(payload, |drag, _, _, cx| {
        cx.new(|_| DraggedPort {
            name: drag.name.clone(),
        })
    })
    .drag_over::<DragPort>(|style, _, _, cx| {
        style
            .border_t_2()
            .border_color(cx.theme().primary)
            .bg(cx.theme().primary.opacity(0.10))
    })
    .on_drop::<DragPort>(cx.listener(move |this, dragged: &DragPort, window, cx| {
        if dragged.revision == this.core.config_revision()
            && this.active_tab == crate::ui::NavTab::Ports
        {
            reorder_to(this, &dragged.id, &target, window, cx);
        }
    }))
}

fn reorder_to(
    this: &mut ProxyFilterApp,
    dragged: &str,
    target: &str,
    window: &mut Window,
    cx: &mut Context<ProxyFilterApp>,
) {
    let (_, mut cfg) = this.core.config_snapshot();
    let mut ids: Vec<String> = cfg.proxy_ports.iter().map(|p| p.id.clone()).collect();
    if !move_block(&mut ids, &this.ports.selected, dragged, target) {
        return;
    }
    cfg.proxy_ports
        .sort_by_key(|p| ids.iter().position(|x| x == &p.id).unwrap_or(usize::MAX));
    this.change_config(
        tr::reordered(),
        window,
        cx,
        move |c| c.proxy_ports = cfg.proxy_ports.clone(),
        |_, _, _, _| {},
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
