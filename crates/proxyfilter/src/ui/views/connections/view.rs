//! How the connection list is shown and what is picked in it: view kind, open
//! programs, the focused line, live speeds and the order held under the
//! pointer. None of it touches the records themselves.
use super::speeds::{Speed, Speeds};
use super::ConnStateFilter;
use crate::ui::prefs::UiPrefs;
use crate::ui::widgets::hold::Hold;
use crate::ui::{ProtoFilter, ProxyFilterApp};
use gpui_kit::*;
use proxyfilter_core::ConnectionRecord;
use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
use std::rc::Rc;

#[derive(Clone, PartialEq, Eq)]
pub(super) struct NaturalKey {
    pub len: usize,
    pub first_id: u64,
    pub last_id: u64,
    pub total_bytes: u64,
    pub revision: u64,
    pub grouped: bool,
    pub sort: super::ConnSort,
    pub sort_desc: bool,
    pub proto: ProtoFilter,
    pub state: ConnStateFilter,
    pub search: String,
    pub content_w_bits: u32,
    pub open_count: usize,
}

/// The four ways to read connections.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ui) enum ViewKind {
    List,
    Programs,
    Log,
    History,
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
    pub(in crate::ui) history: bool,
    pub(super) history_scroll: UniformListScrollHandle,
    /// Programs whose connections are listed under them.
    pub(super) open: BTreeSet<String>,
    pub(super) focus: Option<Focus>,
    /// The focus came from a right click: the panel stays closed, so it does
    /// not slide in under the pointer and take the menu's place.
    pub(in crate::ui) menu_focus: bool,
    pub(in crate::ui) speeds: Speeds,
    /// Speeds that belong to the frozen list.
    pub(in crate::ui) frozen_speeds: Option<HashMap<u64, Speed>>,
    pub(in crate::ui) menu_open: bool,
    /// Focus of the row menu, to tell when it closed.
    pub(super) menu: Rc<RefCell<Option<FocusHandle>>>,
    pub(in crate::ui) hovered: bool,
    /// Ids and programs in the order on screen, kept while the pointer is on
    /// the table.
    rows: Hold<u64>,
    programs: Hold<String>,
    /// Cached column natural widths so hover/scroll frames skip scanning all rows.
    pub(super) natural_cache: RefCell<Option<(NaturalKey, HashMap<&'static str, f32>)>>,
}

impl View {
    pub(in crate::ui) fn new(prefs: &UiPrefs) -> Self {
        Self {
            grouped: prefs.conn_grouped,
            log: false,
            history: false,
            history_scroll: UniformListScrollHandle::new(),
            open: BTreeSet::new(),
            focus: None,
            menu_focus: false,
            speeds: Speeds::default(),
            frozen_speeds: None,
            menu_open: false,
            menu: Rc::default(),
            hovered: false,
            rows: Hold::default(),
            programs: Hold::default(),
            natural_cache: RefCell::default(),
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
        self.rows.held()
    }

    pub(in crate::ui) fn hover_frozen(&self, hold_order: bool) -> bool {
        hold_order && self.hovered && !self.log && !self.history
    }

    pub(in crate::ui) fn sync_hold<T: Clone>(
        &mut self,
        hold_order: bool,
        batch_empty: bool,
        frozen: &mut Option<T>,
        snapshot: &T,
    ) {
        if batch_empty && !self.menu_open && !self.hover_frozen(hold_order) {
            *frozen = None;
            self.frozen_speeds = None;
        } else if frozen.is_none() {
            *frozen = Some(snapshot.clone());
            self.frozen_speeds = Some(self.speeds.current().clone());
        }
    }

    /// Sorting or filtering anew starts from a fresh order.
    pub(in crate::ui) fn release_order(&mut self) {
        self.rows.release();
        self.programs.release();
    }

    pub(super) fn keep_order(&self, rows: &mut [&ConnectionRecord]) {
        self.rows.apply(rows, |row| &row.id);
    }

    /// A program stays where it is even when the connection that placed it
    /// has gone.
    pub(super) fn keep_programs<T>(&self, programs: &mut [T], key: impl Fn(&T) -> &String) {
        self.programs.apply(programs, key);
    }

    #[cfg(test)]
    pub(super) fn hold_for_test(&mut self, rows: Vec<u64>, programs: Vec<String>) {
        self.rows.start(|| rows);
        self.programs.start(|| programs);
    }
}

impl ProxyFilterApp {
    pub(in crate::ui) fn conn_view_kind(&self) -> ViewKind {
        if self.conn_view.history {
            ViewKind::History
        } else if self.conn_view.log {
            ViewKind::Log
        } else if self.conn_view.grouped {
            ViewKind::Programs
        } else {
            ViewKind::List
        }
    }

    pub(in crate::ui) fn show_conn_view(&mut self, kind: ViewKind) {
        self.conn_view.log = kind == ViewKind::Log;
        self.conn_view.history = kind == ViewKind::History;
        if matches!(kind, ViewKind::List | ViewKind::Programs) {
            self.conn_view.grouped = kind == ViewKind::Programs;
            self.save_ui_prefs();
        }
        self.conn_view.release_order();
        self.conn_view.hovered = false;
        self.sync_conn_hold();
        self.conn_scroll.scroll_to_item(0, ScrollStrategy::Top);
        self.conn_view
            .history_scroll
            .scroll_to_item(0, ScrollStrategy::Top);
    }

    /// The pointer came onto the connection table or left it. It may leave
    /// for a row menu that reaches past the table: the rows stay held then.
    pub(super) fn hover_connections(&mut self, inside: bool, cx: &App) {
        self.conn_view.hovered = inside;
        if inside {
            self.capture_order(cx);
        } else if !self.conn_view.menu_open {
            self.conn_view.release_order();
        }
        self.sync_conn_hold();
    }

    fn capture_order(&mut self, cx: &App) {
        if !self.desk.hold_order
            || self.conn_view.log
            || self.conn_view.history
            || self.conn_view.order_held()
        {
            return;
        }
        let ids = super::batch_bar::visible_ids(self, cx);
        let programs = super::lines::program_order(self, cx);
        self.conn_view.rows.start(|| ids);
        self.conn_view.programs.start(|| programs);
    }

    /// Once a second, before new figures come in: note the order on screen
    /// while the pointer is on the table, and let go when a row menu closed.
    pub(in crate::ui) fn hold_tables(&mut self, window: &Window, cx: &App) {
        let sockets = self.active_tab == crate::ui::NavTab::Tools
            && self.tool_tab == crate::ui::ToolTab::Sockets;
        if !sockets || !self.desk.hold_order {
            self.port_lookup.release_order();
        } else if self.port_lookup.hovered() {
            self.port_lookup.hold_order(cx);
        }
        if self.conn_view.menu_open {
            let menu = self.conn_view.menu.borrow().clone();
            if !menu.is_some_and(|menu| menu.contains_focused(window, cx)) {
                self.conn_view.menu_open = false;
                self.sync_conn_hold();
            }
        }
        if self.active_tab != crate::ui::NavTab::Connections {
            self.conn_view.hovered = false;
        }
        if self.active_tab != crate::ui::NavTab::Connections
            || !self.desk.hold_order
            || (!self.conn_view.hovered && !self.conn_view.menu_open)
        {
            self.conn_view.release_order();
        } else if self.conn_view.hovered {
            self.capture_order(cx);
        }
        self.sync_conn_hold();
    }
}
