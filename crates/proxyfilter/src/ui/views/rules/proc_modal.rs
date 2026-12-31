//! The program picker: one dialog for every way to name a program in a rule.
//!
//! Four tabs feed one shared selection: programs running now, the program
//! behind a window the user drags onto (with its helper processes), programs
//! with open connections, and program files in a folder, running or not. The
//! rules toolbar opens it to create a rule at once, the rule editor to add
//! programs to the open draft, the connections page to act on ticked rows.
mod apply;
mod connections;
mod dialog;
mod folder;
#[cfg(target_arch = "wasm32")]
mod host;
mod recent;
mod rows;
mod ruled;
mod running;
pub(in crate::ui) mod select;
mod target;
mod window;

pub(in crate::ui) use dialog::{close as escape, render};
pub(in crate::ui) use rows::{copy_path, reveal};
pub(in crate::ui) use select::Program;
pub(in crate::ui) use target::find_window;

use crate::i18n::rules::programs as tr;
use crate::system::window_pick::{availability, Availability};
use crate::ui::{app_icons, ProxyFilterApp};
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::*;
use proxyfilter_engine::{build_app_snapshot, AppProcessSnapshot, ProcessNode};
#[cfg(not(target_arch = "wasm32"))]
use proxyfilter_engine::{
    list_process_nodes, list_running_processes, list_system_connections, list_system_interfaces,
};
use select::{ProcQuickFilter, ProcSort, Ticks};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::ui) enum ProcModalTarget {
    /// Create a rule from the selection.
    QuickCreate,
    /// Append selected program names to the open rule draft.
    DraftApps,
    /// Append selected target hosts (and optional apps/ports) to the open rule draft.
    DraftHosts,
}

/// Where the listed programs or connections come from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::ui) enum Source {
    Running,
    Window,
    Recent,
    Connections,
    Folder,
}

/// A selectable connection row from `Recent` or `Connections`, keeping its
/// target host/port even when its owning program name is unavailable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ConnPick {
    pub key: String,
    pub label: String,
    pub host: Option<String>,
    pub port: Option<u16>,
    pub program: Program,
}

/// One frozen look at the system, taken off the UI thread.
#[derive(Default)]
struct Snapshot {
    items: Vec<AppProcessSnapshot>,
    nodes: Vec<ProcessNode>,
    connections: Vec<connections::ConnRow>,
}

pub(in crate::ui) struct ProcModalState {
    pub target: ProcModalTarget,
    source: Source,
    filter: ProcQuickFilter,
    /// Column and direction of the running list; `None` is busiest first.
    sort: Option<(ProcSort, bool)>,
    open_only: bool,
    exclude_loopback: bool,
    loading: bool,
    captured_at: String,
    generation: u64,
    pub items: Vec<AppProcessSnapshot>,
    nodes: Vec<ProcessNode>,
    recent: Vec<recent::RecentItem>,
    connections: Vec<connections::ConnRow>,
    ticks: Ticks,
    /// Which saved rule names each listed program.
    marks: ruled::Marks,
    conn_picks: Vec<ConnPick>,
    conn_anchor: Option<String>,
    include_apps: bool,
    include_hosts: bool,
    include_ports: bool,
    search: Entity<InputState>,
    scroll: UniformListScrollHandle,
    access: Availability,
    drag: Option<target::Drag>,
    family: Option<window::Family>,
    folder: folder::FolderState,
    _subs: [Subscription; 2],
}

impl ProcModalState {
    pub(in crate::ui) fn open(
        app: &mut ProxyFilterApp,
        target: ProcModalTarget,
        source: Source,
        programs: Vec<Program>,
        window: &mut Window,
        cx: &mut Context<ProxyFilterApp>,
    ) {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder(tr::search()));
        let path = cx.new(|cx| InputState::new(window, cx).placeholder(tr::path_placeholder()));
        let subs = [
            cx.subscribe(&search, |_, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            }),
            cx.subscribe_in(&path, window, |this, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    folder::open_typed_path(this, window, cx);
                }
            }),
        ];
        let generation = app.proc_modal_epoch.wrapping_add(1);
        app.proc_modal_epoch = generation;
        let mut ticks = Ticks::default();
        for program in programs {
            ticks.add(program);
        }
        let recent = recent::rows_from(
            &app.snapshot.recent_connections,
            &crate::ui::views::connections::proxy_names(app),
        );
        #[cfg(target_arch = "wasm32")]
        app.core.request_poll();
        app.proc_modal = Some(Self {
            target,
            source,
            filter: ProcQuickFilter::All,
            sort: None,
            open_only: true,
            exclude_loopback: false,
            loading: true,
            captured_at: String::new(),
            generation,
            items: Vec::new(),
            nodes: Vec::new(),
            recent,
            connections: Vec::new(),
            ticks,
            marks: ruled::Marks::read(&app.core.config.read().rules),
            conn_picks: Vec::new(),
            conn_anchor: None,
            include_apps: target != ProcModalTarget::DraftHosts,
            include_hosts: target == ProcModalTarget::DraftHosts,
            include_ports: false,
            search,
            scroll: UniformListScrollHandle::new(),
            access: availability(window),
            drag: None,
            family: None,
            folder: folder::FolderState::new(path),
            _subs: subs,
        });
        capture(app, cx);
    }

    pub(in crate::ui) fn refresh_language(&self, window: &mut Window, cx: &mut App) {
        self.search.update(cx, |input, cx| {
            input.set_placeholder(tr::search(), window, cx);
        });
        self.folder.path.update(cx, |input, cx| {
            input.set_placeholder(tr::path_placeholder(), window, cx);
        });
    }

    fn query(&self, cx: &App) -> String {
        self.search.read(cx).value().to_string()
    }

    /// The programs of the current tab in the order on screen.
    fn visible(&self, cx: &App) -> Vec<Program> {
        let query = self.query(cx);
        match self.source {
            Source::Running => running::visible(self, &query),
            Source::Window => window::visible(self, &query),
            Source::Recent => recent::visible(self, &query),
            Source::Connections => connections::visible(self, &query),
            Source::Folder => folder::visible(self, &query),
        }
    }

    fn visible_conns(&self, cx: &App) -> Vec<ConnPick> {
        let query = self.query(cx);
        match self.source {
            Source::Recent => recent::visible_picks(self, &query),
            Source::Connections => connections::visible_picks(self, &query),
            _ => Vec::new(),
        }
    }

    fn is_conn_source(&self) -> bool {
        matches!(self.source, Source::Recent | Source::Connections)
    }

    fn has_conn(&self, key: &str) -> bool {
        self.conn_picks.iter().any(|p| p.key == key)
    }

    fn add_conn(&mut self, pick: ConnPick) {
        if !self.has_conn(&pick.key) {
            if self.include_apps && pick.program.usable() {
                self.ticks.add(pick.program.clone());
            }
            self.conn_picks.push(pick);
        }
    }

    fn remove_conn(&mut self, key: &str) {
        self.conn_picks.retain(|p| p.key != key);
    }

    fn click_conn(&mut self, pick: &ConnPick, shift: bool, visible: &[ConnPick]) {
        let place = |key: &str| visible.iter().position(|p| p.key == key);
        let range = self
            .conn_anchor
            .as_deref()
            .filter(|_| shift)
            .and_then(|anchor| Some((place(anchor)?, place(&pick.key)?)));
        match range {
            Some((a, b)) => {
                for item in &visible[a.min(b)..=a.max(b)] {
                    self.add_conn(item.clone());
                }
            }
            None if self.has_conn(&pick.key) => {
                self.remove_conn(&pick.key);
                if self.include_apps && pick.program.usable() {
                    let still_used = self
                        .conn_picks
                        .iter()
                        .any(|c| c.program.same(&pick.program));
                    if !still_used {
                        self.ticks.remove(&pick.program);
                    }
                }
            }
            None => self.add_conn(pick.clone()),
        }
        self.conn_anchor = Some(pick.key.clone());
    }

    /// `(selectable_count, all_visible_selected)` for the current tab.
    fn selection_summary(&self, cx: &App) -> (usize, bool) {
        if self.is_conn_source() {
            let list = self.visible_conns(cx);
            let count = list.len();
            let all = count > 0 && list.iter().all(|c| self.has_conn(&c.key));
            return (count, all);
        }
        let usable: Vec<Program> = self
            .visible(cx)
            .into_iter()
            .filter(Program::usable)
            .collect();
        let count = usable.len();
        let all = count > 0 && usable.iter().all(|p| self.ticks.has(p));
        (count, all)
    }

    /// Select all visible items on the current tab, or clear them when all are selected.
    fn toggle_visible_all(&mut self, cx: &App) {
        let (count, all) = self.selection_summary(cx);
        if count == 0 {
            return;
        }
        if self.is_conn_source() {
            let list = self.visible_conns(cx);
            if all {
                for item in &list {
                    self.remove_conn(&item.key);
                    if self.include_apps && item.program.usable() {
                        let still_used = self
                            .conn_picks
                            .iter()
                            .any(|c| c.program.same(&item.program));
                        if !still_used {
                            self.ticks.remove(&item.program);
                        }
                    }
                }
            } else {
                for item in list {
                    self.add_conn(item);
                }
            }
        } else {
            let list = self.visible(cx);
            if all {
                for program in &list {
                    self.ticks.remove(program);
                }
            } else {
                for program in list {
                    self.ticks.add(program);
                }
            }
        }
    }

    fn clear_all_picks(&mut self) {
        self.ticks.clear();
        self.conn_picks.clear();
        self.conn_anchor = None;
    }

    fn any_picked(&self) -> bool {
        !self.ticks.is_empty() || !self.conn_picks.is_empty()
    }

    fn show(&mut self, source: Source) {
        if self.source != source {
            self.source = source;
            self.scroll = UniformListScrollHandle::new();
        }
    }

    /// Show a list the user just asked for. The search was typed for the
    /// list before it and would silently hide part of this one.
    fn show_new(&mut self, source: Source, window: &mut Window, cx: &mut App) {
        self.show(source);
        self.search
            .update(cx, |input, cx| input.set_value("", window, cx));
    }
}

/// About as many rows as the dialog shows without scrolling.
#[cfg(not(target_arch = "wasm32"))]
const FIRST_ICONS: usize = 32;

/// Read the system again. Ticks stay: a program the user chose does not stop
/// being their choice because it has exited meanwhile.
fn capture(app: &mut ProxyFilterApp, cx: &mut Context<ProxyFilterApp>) {
    let telemetry = app.snapshot.app_summaries.clone();
    let recent_rows = recent::rows_from(
        &app.snapshot.recent_connections,
        &crate::ui::views::connections::proxy_names(app),
    );
    let Some(modal) = &mut app.proc_modal else {
        return;
    };
    modal.recent = recent_rows;
    modal.marks = ruled::Marks::read(&app.core.config.read().rules);
    modal.loading = true;
    let generation = modal.generation;
    #[cfg(target_arch = "wasm32")]
    {
        cx.spawn(async move |weak, cx| {
            let processes_fut = proxyfilter_engine::list_running_processes_async();
            let table_fut = proxyfilter_engine::list_system_connections_async();
            let nics_fut = proxyfilter_engine::try_list_system_interfaces_async();
            let nodes_fut = proxyfilter_engine::list_process_nodes_async();
            let processes = processes_fut.await;
            let table = table_fut.await.unwrap_or_default();
            let nics = nics_fut.await.unwrap_or_default();
            let nodes = nodes_fut.await;
            let processes = select::every_process(processes, &nodes);
            let items = build_app_snapshot(&processes, &table, &nics, &telemetry);
            let connections = connections::rows_from(&table, &nodes);
            let snapshot = Snapshot {
                items,
                nodes,
                connections,
            };
            let captured_at = chrono::Local::now().format("%H:%M:%S").to_string();
            let _ = weak.update(cx, |app, cx| {
                let Some(modal) = app
                    .proc_modal
                    .as_mut()
                    .filter(|m| m.generation == generation)
                else {
                    return;
                };
                for item in &snapshot.items {
                    app_icons::warm_name_index(&item.name, &item.path);
                }
                app.detected_cores = snapshot
                    .items
                    .iter()
                    .filter(|item| item.proxy_core && super::pickers::usable_name(&item.name))
                    .map(|item| item.name.clone())
                    .collect();
                modal.items = snapshot.items;
                modal.nodes = snapshot.nodes;
                modal.connections = snapshot.connections;
                modal.captured_at = captured_at;
                modal.loading = false;
                cx.notify();
            });
        })
        .detach();
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let task = cx.background_executor().spawn(async move {
            let nodes = list_process_nodes();
            let processes = select::every_process(list_running_processes(), &nodes);
            let table = list_system_connections().unwrap_or_default();
            let items =
                build_app_snapshot(&processes, &table, &list_system_interfaces(), &telemetry);
            let connections = connections::rows_from(&table, &nodes);
            // Reading these from the program files is slow the first time, and
            // the list asks for them while it draws.
            for item in &items {
                let _ = crate::ui::app_names::friendly(&item.path);
            }
            for item in items.iter().take(FIRST_ICONS) {
                let _ = app_icons::resolve(&item.path, &item.name);
            }
            Snapshot {
                items,
                nodes,
                connections,
            }
        });
        cx.spawn(async move |weak, cx| {
            let snapshot = task.await;
            let captured_at = chrono::Local::now().format("%H:%M:%S").to_string();
            let _ = weak.update(cx, |app, cx| {
                let Some(modal) = app
                    .proc_modal
                    .as_mut()
                    .filter(|m| m.generation == generation)
                else {
                    return;
                };
                for item in &snapshot.items {
                    app_icons::warm_name_index(&item.name, &item.path);
                }
                app.detected_cores = snapshot
                    .items
                    .iter()
                    .filter(|item| item.proxy_core && super::pickers::usable_name(&item.name))
                    .map(|item| item.name.clone())
                    .collect();
                modal.items = snapshot.items;
                modal.nodes = snapshot.nodes;
                modal.connections = snapshot.connections;
                modal.captured_at = captured_at;
                modal.loading = false;
                cx.notify();
            });
        })
        .detach();
    }
}
