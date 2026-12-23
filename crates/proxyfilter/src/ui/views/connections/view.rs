//! How the connection list is shown and what is picked in it: view kind, open
//! programs, the focused line, live speeds and the order held under the
//! pointer. None of it touches the records themselves.
use super::speeds::{Speed, Speeds};
use crate::ui::prefs::UiPrefs;
use crate::ui::ProxyFilterApp;
use gpui_kit::*;
use proxyfilter_core::ConnectionRecord;
use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
use std::rc::Rc;

/// The three ways to read the same connections.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ui) enum ViewKind {
    List,
    Programs,
    Log,
}

/// The line the keyboard and the details panel follow.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::ui) enum Focus {
    Conn(u64),
    Program(String),
}

pub(in crate::ui) struct View {
    pub(in crate::ui) grouped: bool,
    pub(in crate::ui) log: bool,
    /// Programs whose connections are listed under them.
    pub(super) open: BTreeSet<String>,
    pub(super) focus: Option<Focus>,
    pub(in crate::ui) speeds: Speeds,
    /// Speeds that belong to the frozen list.
    pub(in crate::ui) frozen_speeds: Option<HashMap<u64, Speed>>,
    pub(in crate::ui) menu_open: bool,
    /// Focus of the row menu, to tell when it closed.
    pub(super) menu: Rc<RefCell<Option<FocusHandle>>>,
    pub(super) hovered: bool,
    /// Ids in the order on screen, kept while the pointer rests on the rows.
    order: Option<Vec<u64>>,
}

impl View {
    pub(in crate::ui) fn new(prefs: &UiPrefs) -> Self {
        Self {
            grouped: prefs.conn_grouped,
            log: false,
            open: BTreeSet::new(),
            focus: None,
            speeds: Speeds::default(),
            frozen_speeds: None,
            menu_open: false,
            menu: Rc::default(),
            hovered: false,
            order: None,
        }
    }

    pub(super) fn speed(&self, id: u64) -> Speed {
        self.frozen_speeds
            .as_ref()
            .unwrap_or(self.speeds.current())
            .get(&id)
            .copied()
            .unwrap_or_default()
    }

    pub(in crate::ui) fn order_held(&self) -> bool {
        self.order.is_some()
    }

    /// Sorting or filtering anew starts from a fresh order.
    pub(in crate::ui) fn release_order(&mut self) {
        self.order = None;
    }

    /// Put rows back where they were. Rows that arrived since come last, so
    /// nothing under the pointer moves.
    pub(super) fn keep_order(&self, rows: &mut [&ConnectionRecord]) {
        if let Some(order) = &self.order {
            keep_order(order, rows);
        }
    }
}

fn keep_order(order: &[u64], rows: &mut [&ConnectionRecord]) {
    let place: HashMap<u64, usize> = order.iter().enumerate().map(|(ix, id)| (*id, ix)).collect();
    rows.sort_by_key(|row| place.get(&row.id).copied().unwrap_or(usize::MAX));
}

impl ProxyFilterApp {
    pub(in crate::ui) fn conn_view_kind(&self) -> ViewKind {
        if self.conn_view.log {
            ViewKind::Log
        } else if self.conn_view.grouped {
            ViewKind::Programs
        } else {
            ViewKind::List
        }
    }

    pub(in crate::ui) fn show_conn_view(&mut self, kind: ViewKind) {
        self.conn_view.log = kind == ViewKind::Log;
        if kind != ViewKind::Log {
            self.conn_view.grouped = kind == ViewKind::Programs;
            self.save_ui_prefs();
        }
        self.conn_view.release_order();
        self.conn_scroll.scroll_to_item(0, ScrollStrategy::Top);
    }

    /// Once a second, before new figures come in: note the order on screen
    /// while the pointer is on the rows, and let go when a row menu closed.
    pub(in crate::ui) fn hold_connections(&mut self, window: &Window, cx: &App) {
        if self.conn_view.menu_open {
            let menu = self.conn_view.menu.borrow().clone();
            if !menu.is_some_and(|menu| menu.contains_focused(window, cx)) {
                self.conn_view.menu_open = false;
                self.sync_conn_hold();
            }
        }
        if !self.conn_view.hovered || self.active_tab != crate::ui::NavTab::Connections {
            self.conn_view.order = None;
        } else if self.conn_view.order.is_none() {
            self.conn_view.order = Some(super::batch_bar::visible_ids(self, cx));
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn rows_under_the_pointer_stay_and_new_ones_come_last() {
        let records: Vec<_> = [5, 9, 1, 7].map(super::super::tests::row).into();
        let mut rows: Vec<_> = records.iter().collect();
        // 3 has gone, 9 is new.
        super::keep_order(&[1, 3, 7, 5], &mut rows);
        assert_eq!(rows.iter().map(|r| r.id).collect::<Vec<_>>(), [1, 7, 5, 9]);
    }
}
