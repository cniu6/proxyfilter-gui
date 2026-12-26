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
mod rows;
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
use proxyfilter_engine::{
    build_app_snapshot, list_process_nodes, list_running_processes, list_system_connections,
    list_system_interfaces, AppProcessSnapshot, ProcessNode,
};
use select::{ProcQuickFilter, ProcSort, Ticks};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::ui) enum ProcModalTarget {
    /// Create a rule from the selection.
    QuickCreate,
    /// Append the selection to the open rule draft.
    DraftApps,
}

/// Where the listed programs come from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::ui) enum Source {
    Running,
    Window,
    Connections,
    Folder,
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
    loading: bool,
    captured_at: String,
    generation: u64,
    pub items: Vec<AppProcessSnapshot>,
    nodes: Vec<ProcessNode>,
    connections: Vec<connections::ConnRow>,
    ticks: Ticks,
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
        app.proc_modal = Some(Self {
            target,
            source,
            filter: ProcQuickFilter::All,
            sort: None,
            open_only: true,
            loading: true,
            captured_at: String::new(),
            generation,
            items: Vec::new(),
            nodes: Vec::new(),
            connections: Vec::new(),
            ticks,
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
            Source::Connections => connections::visible(self, &query),
            Source::Folder => folder::visible(self, &query),
        }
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

/// Read the system again. Ticks stay: a program the user chose does not stop
/// being their choice because it has exited meanwhile.
fn capture(app: &mut ProxyFilterApp, cx: &mut Context<ProxyFilterApp>) {
    let telemetry = app.snapshot.app_summaries.clone();
    let Some(modal) = &mut app.proc_modal else {
        return;
    };
    modal.loading = true;
    let generation = modal.generation;
    let task = cx.background_executor().spawn(async move {
        let processes = list_running_processes();
        let table = list_system_connections().unwrap_or_default();
        let items = build_app_snapshot(&processes, &table, &list_system_interfaces(), &telemetry);
        let nodes = list_process_nodes();
        let connections = connections::rows_from(&table, &nodes);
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
