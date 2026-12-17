//! Port/socket lookup state. One generation-guarded background snapshot is
//! shared by the whole page; auto refresh, freeze and language changes never
//! mutate the snapshot in place or start a second concurrent kernel read.
pub(in crate::ui) use self::query::{Direction, Family, StateFilter};
use super::model::{self, RowId};
use crate::i18n::port_lookup as tr;
use crate::ui::{fields::Field, ProxyFilterApp};
use gpui_kit::component::input::InputEvent;
use gpui_kit::*;
use std::collections::BTreeSet;
#[cfg(test)]
mod tests;
use proxyfilter_engine::connections::{EndpointQuery, PortRange, SocketQuery, StateQuery};
use proxyfilter_engine::ConnectionTable;
use std::cell::RefCell;
use std::time::{Duration, Instant};

mod query;

/// Drafts for the independent offline calculators.
pub(in crate::ui) struct OfflineTools {
    pub(in crate::ui) cidr_input: Field,
    pub(in crate::ui) member_input: Field,
    pub(in crate::ui) endpoint_input: Field,
}

fn port_range(start: &str, end: &str) -> Result<PortRange, &'static str> {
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
    pub(in crate::ui) address: Field,
    pub(in crate::ui) port: Field,
    pub(in crate::ui) port_end: Field,
    pub(in crate::ui) process: Field,
    pub(in crate::ui) pid: Field,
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
            direction: Direction::Local,
            family: Family::Both,
            sort: model::SortColumn::Local,
            sort_desc: false,
            selected: RefCell::default(),
            detail: RefCell::new(None),
            scroll: UniformListScrollHandle::new(),
            address: make_field(tr::address_placeholder),
            port: make_field(tr::port_placeholder),
            port_end: make_field(tr::port_end_placeholder),
            process: make_field(tr::process_placeholder),
            pid: make_field(tr::pid_placeholder),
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
        self.address.refresh(window, cx);
        self.port.refresh(window, cx);
        self.port_end.refresh(window, cx);
        self.process.refresh(window, cx);
        self.pid.refresh(window, cx);
        self.search.refresh(window, cx);
        self.offline_tools.cidr_input.refresh(window, cx);
        self.offline_tools.member_input.refresh(window, cx);
        self.offline_tools.endpoint_input.refresh(window, cx);
    }

    /// Structured query built from the current controls. A blank protocol
    /// pair deliberately matches nothing; every other blank is "no filter".
    pub(in crate::ui) fn query(
        &self,
        cx: &App,
        state: StateQuery,
    ) -> Result<SocketQuery, &'static str> {
        if !self.tcp && !self.udp {
            return Err(tr::both_protocols());
        }
        let addr = self.address.text(cx);
        let addr = if addr.is_empty() {
            None
        } else {
            Some(addr.parse().map_err(|_| tr::err_not_address())?)
        };
        let range = port_range(&self.port.text(cx), &self.port_end.text(cx))?;
        let process = self.process.text(cx);
        let process = (!process.is_empty()).then_some(process);
        let pid = self.pid.text(cx);
        let pid = if pid.is_empty() {
            None
        } else {
            Some(pid.parse::<u32>().map_err(|_| tr::invalid_pid())?)
        };
        let endpoint = EndpointQuery {
            addr,
            port: if range.first == range.last {
                range.first
            } else {
                None
            },
            range,
            family: self.family.query(),
            use_remote: self.direction == Direction::Remote,
        };
        Ok(SocketQuery {
            tcp: self.tcp,
            udp: self.udp,
            local: if self.direction == Direction::Local {
                endpoint
            } else {
                EndpointQuery::default()
            },
            remote: if self.direction == Direction::Remote {
                endpoint
            } else {
                EndpointQuery::default()
            },
            state,
            pid,
            process,
        })
    }

    /// Populate the page once even when periodic refresh is off.
    pub(in crate::ui) fn tick_due(&self) -> bool {
        due(
            self.auto_refresh,
            self.frozen,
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
    /// Freezing preserves the last snapshot for reading and selection.
    pub(in crate::ui) fn finish(
        &mut self,
        request: u64,
        result: Result<ConnectionTable, ReadError>,
    ) {
        if self.worker != Some(request) {
            return;
        }
        self.worker = None;
        if self.frozen {
            return;
        }
        self.last_refresh = Some(Instant::now());
        match result {
            Ok(table) => {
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

    pub(in crate::ui) fn visible_rows(&self, cx: &App) -> Vec<model::Row> {
        let mut rows = Vec::new();
        if let (Some(table), Ok(mut query)) = (&self.snapshot, self.query(cx, StateQuery::Any)) {
            let states = self.state_filter.queries();
            for item in &table.items {
                if states.iter().any(|state| {
                    query.state = *state;
                    proxyfilter_engine::connections::matches(item, &query)
                }) {
                    rows.push(model::Row::new(item));
                }
            }
        }
        let rows = model::visible_filtered(rows, &self.search.text(cx), self.sort, self.sort_desc);
        self.reconcile(&rows);
        rows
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

    pub(in crate::ui) fn clear_filters(&self, window: &mut Window, cx: &mut App) {
        self.address.set_text("", window, cx);
        self.port.set_text("", window, cx);
        self.port_end.set_text("", window, cx);
        self.process.set_text("", window, cx);
        self.pid.set_text("", window, cx);
        self.search.set_text("", window, cx);
    }

    /// Clear drafts from a GPUI listener without borrowing the app twice.
    pub(in crate::ui) fn clear_filters_from_listener(
        &mut self,
        window: &mut Window,
        cx: &mut Context<ProxyFilterApp>,
    ) {
        self.clear_filters(window, cx);
        self.direction = Direction::Local;
        self.family = Family::Both;
        self.tcp = true;
        self.udp = true;
        self.state_filter = StateFilter::default();
        self.selected.borrow_mut().clear();
        *self.detail.borrow_mut() = None;
    }

    /// Jump target used from another page: fill the exact local port and
    /// leave protocol/state unrestricted so the caller needs no callback.
    pub(in crate::ui) fn search_port(&mut self, port: u16, window: &mut Window, cx: &mut App) {
        self.clear_filters(window, cx);
        self.port.set_text(port.to_string(), window, cx);
        self.frozen = false;
        self.show_advanced = false;
        self.last_refresh = None;
        self.scroll = UniformListScrollHandle::new();
        self.direction = Direction::Local;
        self.family = Family::Both;
        self.tcp = true;
        self.udp = true;
        self.state_filter = StateFilter::default();
        self.selected.borrow_mut().clear();
        *self.detail.borrow_mut() = None;
    }
}
