//! The two-tab connection picker state and lifecycle. Reads are
//! user-triggered, generation-guarded and cleared on navigation; connection
//! data lives only inside `Screen` — nothing is logged, copied or persisted.
use super::conn_data::{CondFlags, PickedConn};
use crate::i18n::rules::pickers as tr;
use crate::ui::{fields::Field, NavTab, ProxyFilterApp};
use gpui_kit::component::input::InputEvent;
use gpui_kit::*;
use proxyfilter_engine::{list_system_connections, ConnectionTable};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::ui::views::rules) enum ConnTab {
    Recent,
    System,
}

pub(in crate::ui::views::rules) struct ConnPicker {
    pub open: bool,
    pub tab: ConnTab,
    search: Field,
    _sub: Subscription,
    generation: u64,
    worker: Option<u64>,
    pub batch: Option<ConnectionTable>,
    pub read_error: Option<String>,
    pub scroll: UniformListScrollHandle,
    pub established_only: bool,
    pub exclude_loopback: bool,
    pub selected: Option<PickedConn>,
    pub cond: CondFlags,
}

impl ConnPicker {
    pub(in crate::ui::views::rules) fn new(
        window: &mut Window,
        cx: &mut Context<ProxyFilterApp>,
    ) -> Self {
        let search = Field::new("", tr::search_connections_placeholder, window, cx);
        let entity = search.entity();
        let sub = cx.subscribe(&entity, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.rule_screen.connections.scroll = UniformListScrollHandle::new();
                cx.notify();
            }
        });
        Self {
            open: false,
            tab: ConnTab::Recent,
            search,
            _sub: sub,
            generation: 0,
            worker: None,
            batch: None,
            read_error: None,
            scroll: UniformListScrollHandle::new(),
            established_only: false,
            exclude_loopback: false,
            selected: None,
            cond: CondFlags::new(),
        }
    }

    /// Any worker slot is occupied, including a stale read that cannot be
    /// cancelled; `loading` tells the two apart for the status hint.
    pub fn busy(&self) -> bool {
        self.worker.is_some()
    }

    pub fn loading(&self) -> bool {
        self.worker == Some(self.generation)
    }

    pub(super) fn search_field(&self) -> &Field {
        &self.search
    }

    pub(super) fn query(&self, cx: &App) -> String {
        self.search.text(cx)
    }

    /// Close and invalidate everything. Like `Picker::dismiss` the worker
    /// slot stays occupied until the OS read returns; its result is dropped
    /// by the generation check in `finish`.
    pub fn dismiss(&mut self) {
        self.open = false;
        self.generation = self.generation.wrapping_add(1);
        self.scroll = UniformListScrollHandle::new();
        self.batch = None;
        self.read_error = None;
        self.selected = None;
        self.cond = CondFlags::new();
        self.established_only = false;
        self.exclude_loopback = false;
    }

    /// Start one bounded kernel read for the current generation.
    fn begin_read(&mut self) -> Option<u64> {
        if self.busy() {
            return None;
        }
        self.generation = self.generation.wrapping_add(1);
        self.worker = Some(self.generation);
        self.scroll = UniformListScrollHandle::new();
        self.batch = None;
        self.read_error = None;
        self.selected = None;
        self.worker
    }

    fn finish(
        &mut self,
        request: u64,
        relevant: bool,
        result: Result<ConnectionTable, String>,
    ) -> bool {
        if self.worker != Some(request) {
            return false;
        }
        self.worker = None;
        if !relevant || self.generation != request {
            return false;
        }
        match result {
            Ok(table) => {
                self.batch = Some(table);
                self.read_error = None;
            }
            Err(error) => {
                self.batch = None;
                self.read_error = Some(error);
            }
        }
        true
    }

    /// Select a row; clicking the selected row again clears the choice and
    /// restores the default condition flags.
    pub fn toggle(&mut self, picked: PickedConn) {
        if self.selected.as_ref().is_some_and(|s| s.key == picked.key) {
            self.selected = None;
        } else {
            self.selected = Some(picked);
            self.cond = CondFlags::new();
        }
    }
}

impl ProxyFilterApp {
    /// Open (or retarget) the panel. The system tab reads lazily: the first
    /// visit spawns one background snapshot and later visits reuse it.
    pub(in crate::ui::views::rules) fn open_connections(
        &mut self,
        tab: ConnTab,
        cx: &mut Context<Self>,
    ) {
        {
            let conn = &mut self.rule_screen.connections;
            conn.open = true;
            if conn.tab != tab {
                conn.tab = tab;
                conn.scroll = UniformListScrollHandle::new();
                conn.selected = None;
                conn.cond = CondFlags::new();
            }
        }
        if tab == ConnTab::System {
            self.read_connections(false, cx);
        }
        cx.notify();
    }

    /// Kick off the kernel snapshot when needed; `force` re-reads on demand.
    /// Unsupported platforms show a static note instead of spawning a read.
    pub(super) fn read_connections(&mut self, force: bool, cx: &mut Context<Self>) {
        let request = {
            let conn = &mut self.rule_screen.connections;
            if !conn.open
                || conn.tab != ConnTab::System
                || conn.busy()
                || !cfg!(any(windows, target_os = "linux", target_os = "macos"))
                || (!force && (conn.batch.is_some() || conn.read_error.is_some()))
            {
                return;
            }
            conn.begin_read()
        };
        let Some(request) = request else {
            return;
        };
        let task = cx
            .background_executor()
            .spawn(async { list_system_connections().map_err(|_| "PF8010".to_owned()) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |app, cx| {
                let relevant = app.active_tab == NavTab::Rules && app.rule_screen.connections.open;
                app.rule_screen
                    .connections
                    .finish(request, relevant, result);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}
