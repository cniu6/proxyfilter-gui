//! Port/socket lookup state. One generation-guarded background snapshot is
//! shared by the whole page; auto refresh, freeze and language changes never
//! mutate the snapshot in place or start a second concurrent kernel read.
pub(in crate::ui) use self::query::{Direction, Family, StateFilter};
use super::model::{self, RowId};
use crate::i18n::port_lookup as tr;
use crate::ui::widgets::hold::Hold;
use crate::ui::{fields::Field, ProxyFilterApp};
use gpui_kit::component::input::InputEvent;
use gpui_kit::*;
use std::collections::BTreeSet;
#[cfg(test)]
mod tests;
use proxyfilter_engine::connections::PortRange;
use proxyfilter_engine::ConnectionTable;
use std::cell::RefCell;
use std::time::{Duration, Instant};
use std::{collections::HashMap, rc::Rc, sync::Arc};

mod query;

struct Results {
    filter: query::Filter,
    rows: Rc<Vec<model::Row>>,
    error: Option<&'static str>,
}

/// Drafts for the independent offline calculators.
pub(in crate::ui) struct OfflineTools {
    pub(in crate::ui) cidr_input: Field,
    pub(in crate::ui) member_input: Field,
    pub(in crate::ui) endpoint_input: Field,
}

pub(super) fn port_range(start: &str, end: &str) -> Result<PortRange, &'static str> {
    if start.is_empty() && end.is_empty() {
        return Ok(PortRange::default());
    }
    let parse = |s: &str| {
        s.parse::<u16>()
            .ok()
            .filter(|&p| p != 0)
            .ok_or_else(tr::invalid_port)
    };
    let first = parse(start)?;
    let last = if end.is_empty() { first } else { parse(end)? };
    if first > last {
        return Err(tr::err_reversed_range());
    }
    Ok(PortRange {
        first: Some(first),
        last: Some(last),
    })
}

fn is_auto_frozen(hold_order: bool, hovered: bool, has_snapshot: bool) -> bool {
    hold_order && hovered && has_snapshot
}

fn accepts_snapshot(worker: Option<u64>, request: u64, effective_frozen: bool) -> bool {
    worker == Some(request) && !effective_frozen
}

fn due(auto: bool, frozen: bool, busy: bool, last: Option<Instant>, now: Instant) -> bool {
    !busy
        && !frozen
        && last.is_none_or(|time| {
            auto && now.saturating_duration_since(time) >= Duration::from_secs(2)
        })
}

/// Why the last kernel read failed. Stored as an enum so a language change
/// re-renders the explanation without keeping stale translated text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::ui) enum ReadError {
    Unavailable,
}

impl ReadError {
    pub(in crate::ui) fn label(self) -> &'static str {
        match self {
            Self::Unavailable => tr::unavailable(),
        }
    }
}

/// Everything the page owns. Fields stay as structured values or `Field`
/// entities, so a language switch changes placeholders and labels in place.
pub struct State {
    pub(in crate::ui) snapshot: Option<ConnectionTable>,
    pub(in crate::ui) error: Option<ReadError>,
    pub(in crate::ui) generation: u64,
    pub(in crate::ui) worker: Option<u64>,
    pub(in crate::ui) last_refresh: Option<Instant>,
    pub(in crate::ui) auto_refresh: bool,
    pub(in crate::ui) show_advanced: bool,
    pub(in crate::ui) frozen: bool,
    pub(in crate::ui) tcp: bool,
    pub(in crate::ui) udp: bool,
    pub(in crate::ui) state_filter: StateFilter,
    pub(in crate::ui) direction: Direction,
    pub(in crate::ui) family: Family,
    pub(in crate::ui) sort: model::SortColumn,
    pub(in crate::ui) sort_desc: bool,
    pub(in crate::ui) selected: RefCell<BTreeSet<RowId>>,
    pub(in crate::ui) detail: RefCell<Option<RowId>>,
    pub(in crate::ui) scroll: UniformListScrollHandle,
    results: RefCell<Option<Results>>,
    /// The order on screen, kept while the pointer is on the table.
    hold: Hold<RowId>,
    pub(super) hovered: bool,
    pub(super) icons: HashMap<String, Option<Arc<RenderImage>>>,
    pub(super) icon_task: Option<Task<()>>,
    pub(in crate::ui) search: Field,
    pub(in crate::ui) offline_tools: OfflineTools,
    _subs: Vec<Subscription>,
}

impl State {
    pub(in crate::ui) fn new(window: &mut Window, cx: &mut Context<ProxyFilterApp>) -> Self {
        let mut subs = Vec::new();
        let mut make_field = |placeholder| {
            let field = Field::new("", placeholder, window, cx);
            subs.push(
                cx.subscribe(&field.entity(), |_, _, event: &InputEvent, cx| {
                    if matches!(event, InputEvent::Change) {
                        cx.notify();
                    }
                }),
            );
            field
        };
        Self {
            snapshot: None,
            error: None,
            generation: 0,
            worker: None,
            last_refresh: None,
            auto_refresh: false,
            show_advanced: false,
            frozen: false,
            tcp: true,
            udp: true,
            state_filter: StateFilter::default(),
            direction: Direction::Both,
            family: Family::Both,
            sort: model::SortColumn::Local,
            sort_desc: false,
            selected: RefCell::default(),
            detail: RefCell::new(None),
            scroll: UniformListScrollHandle::new(),
            results: RefCell::default(),
            hold: Hold::default(),
            hovered: false,
            icons: HashMap::new(),
            icon_task: None,
            search: make_field(tr::search_placeholder),
            offline_tools: OfflineTools {
                cidr_input: make_field(tr::cidr_placeholder),
                member_input: make_field(tr::cidr_membership_placeholder),
                endpoint_input: make_field(tr::endpoint_placeholder),
            },
            _subs: subs,
        }
    }

    /// Re-run input placeholders after a language change without resetting
    /// any draft, selection, filter or scroll position.
    pub(in crate::ui) fn refresh(&self, window: &mut Window, cx: &mut App) {
        self.results.borrow_mut().take();
        self.search.refresh(window, cx);
        self.offline_tools.cidr_input.refresh(window, cx);
        self.offline_tools.member_input.refresh(window, cx);
        self.offline_tools.endpoint_input.refresh(window, cx);
    }

    pub(in crate::ui) fn auto_frozen(&self, hold_order: bool) -> bool {
        is_auto_frozen(hold_order, self.hovered, self.snapshot.is_some())
    }

    pub(in crate::ui) fn effective_frozen(&self, hold_order: bool) -> bool {
        self.frozen || self.auto_frozen(hold_order)
    }

    /// Populate the page once even when periodic refresh is off.
    pub(in crate::ui) fn tick_due(&self, hold_order: bool) -> bool {
        due(
            self.auto_refresh,
            self.effective_frozen(hold_order),
            self.worker.is_some(),
            self.last_refresh,
            Instant::now(),
        )
    }

    pub(in crate::ui) fn scroll(&self) -> &UniformListScrollHandle {
        &self.scroll
    }

    pub(in crate::ui) fn supported() -> bool {
        cfg!(any(windows, target_os = "linux", target_os = "macos"))
    }

    pub(in crate::ui) fn loading(&self) -> bool {
        self.worker == Some(self.generation)
    }

    pub(in crate::ui) fn begin_read(&mut self) -> Option<u64> {
        if self.frozen || self.worker.is_some() || !Self::supported() {
            return None;
        }
        self.generation = self.generation.wrapping_add(1);
        self.worker = Some(self.generation);
        self.error = None;
        Some(self.generation)
    }

    /// Apply one kernel result only when it is still the newest request.
    /// Freezing (manual or hover auto-freeze) preserves the last snapshot for
    /// reading and selection.
    pub(in crate::ui) fn finish(
        &mut self,
        request: u64,
        result: Result<ConnectionTable, ReadError>,
        hold_order: bool,
    ) {
        if self.worker != Some(request) {
            return;
        }
        let accept = accepts_snapshot(self.worker, request, self.effective_frozen(hold_order));
        self.worker = None;
        if !accept {
            return;
        }
        self.last_refresh = Some(Instant::now());
        match result {
            Ok(table) => {
                self.results.get_mut().take();
                self.snapshot = Some(table);
                self.error = None;
            }
            Err(error) => self.error = Some(error),
        }
    }

    /// Keep only rows still present in the newest snapshot. A refresh with new
    /// rows in front of an existing socket never changes its identity. The
    /// RefCells let the render-only visible_rows call prune selection before
    /// every consumer reads it, without a second &mut borrow of the app.
    fn reconcile(&self, rows: &[model::Row]) {
        if !self.selected.borrow().is_empty() {
            let visible: BTreeSet<_> = rows.iter().map(|row| &row.id).collect();
            self.selected.borrow_mut().retain(|id| visible.contains(id));
        }
        let detail = model::live_selection(self.detail.borrow().as_ref(), rows);
        *self.detail.borrow_mut() = detail;
    }

    /// Animation frames, selection and clipboard actions share the same filtered rows.
    pub(super) fn visible_rows(&self, cx: &App) -> Rc<Vec<model::Row>> {
        let filter = query::Filter {
            text: self.search.text(cx),
            tcp: self.tcp,
            udp: self.udp,
            side: self.direction,
            family: self.family,
            states: self.state_filter,
            sort: self.sort,
            desc: self.sort_desc,
        };
        let mut cache = self.results.borrow_mut();
        if let Some(previous) = cache.as_ref() {
            if previous.filter == filter {
                return previous.rows.clone();
            }
            if previous.filter.text != filter.text {
                self.scroll.scroll_to_item(0, ScrollStrategy::Top);
            }
        }
        let (mut rows, error) = match self.snapshot.as_ref().map(|table| filter.apply(table)) {
            Some(Ok(rows)) => (rows, None),
            Some(Err(error)) => (Rc::default(), Some(error)),
            None => (Rc::default(), None),
        };
        if self.hold.held() {
            let list: &mut Vec<model::Row> = Rc::make_mut(&mut rows);
            self.hold.apply(list, |row| &row.id);
        }
        self.reconcile(&rows);
        *cache = Some(Results {
            filter,
            rows: rows.clone(),
            error,
        });
        rows
    }

    pub(in crate::ui) fn hovered(&self) -> bool {
        self.hovered
    }

    pub(in crate::ui) fn order_held(&self) -> bool {
        self.hold.held()
    }

    /// Note the order on screen, to keep rows where they are.
    pub(in crate::ui) fn hold_order(&mut self, cx: &App) {
        if !self.hold.held() {
            let rows = self.visible_rows(cx);
            if !rows.is_empty() {
                self.hold
                    .start(|| rows.iter().map(|row| row.id.clone()).collect());
            }
        }
    }

    /// Sort anew, if an order was held.
    pub(in crate::ui) fn release_order(&mut self) {
        if self.hold.release() {
            self.results.get_mut().take();
        }
    }

    /// Clear transient hover state when leaving the table's tab.
    pub(in crate::ui) fn clear_hover(&mut self) {
        self.hovered = false;
        self.release_order();
    }

    pub(super) fn filter_error(&self) -> Option<&'static str> {
        self.results
            .borrow()
            .as_ref()
            .and_then(|result| result.error)
    }

    pub(in crate::ui) fn toggle_selected(&mut self, id: RowId, extend: bool, rows: &[model::Row]) {
        let Some(index) = rows.iter().position(|r| r.id == id) else {
            return;
        };
        let selected = self.selected.get_mut();
        let anchor = self.detail.get_mut();
        if let Some(start) = anchor
            .as_ref()
            .filter(|_| extend)
            .and_then(|a| rows.iter().position(|r| r.id == *a))
        {
            selected.extend(
                rows[start.min(index)..=start.max(index)]
                    .iter()
                    .map(|r| r.id.clone()),
            );
        } else if !selected.remove(&id) {
            selected.insert(id.clone());
        }
        *anchor = selected.contains(&id).then_some(id);
    }

    pub(super) fn clear_filters_from_listener(&mut self, window: &mut Window, cx: &mut App) {
        self.search.set_text("", window, cx);
        self.direction = Direction::Both;
        self.family = Family::Both;
        self.tcp = true;
        self.udp = true;
        self.state_filter = StateFilter::default();
        self.selected.get_mut().clear();
        *self.detail.get_mut() = None;
        self.scroll = UniformListScrollHandle::new();
    }

    /// Jump target used from another page: fill the exact local port and
    /// leave protocol/state unrestricted so the caller needs no callback.
    pub(in crate::ui) fn search_port(&mut self, port: u16, window: &mut Window, cx: &mut App) {
        self.clear_filters_from_listener(window, cx);
        self.search.set_text(format!(":{port}"), window, cx);
        self.direction = Direction::Local;
        self.frozen = false;
        self.show_advanced = false;
        self.last_refresh = None;
    }
}
