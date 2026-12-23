//! Live connection records: one dense, virtualised table that is always the
//! current snapshot (pause freezes it), sortable by clicking a header, with a
//! detail panel for the selected row and an optional plain-text log view.
//! Records are never copied by clicking; a live view has nothing to copy.
mod batch;
mod batch_bar;
#[cfg(test)]
mod batch_tests;
pub(in crate::ui) mod display;
mod page;
mod row_menu;
pub(in crate::ui) mod table;
#[cfg(test)]
mod tests;

pub(in crate::ui) use batch::BatchState;
pub use page::render;

use crate::i18n::{common, connections as tr};
use crate::ui::{ProtoFilter, ProxyFilterApp};
use gpui_kit::App;
use proxyfilter_core::{ConnectionRecord, ConnectionState, TelemetrySnapshot, TransportProtocol};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(in crate::ui) enum ConnStateFilter {
    #[default]
    All,
    Active,
    Closed,
    Blocked,
    Error,
}

impl ConnStateFilter {
    const ALL: [Self; 5] = [
        Self::All,
        Self::Active,
        Self::Closed,
        Self::Blocked,
        Self::Error,
    ];

    fn matches(self, state: ConnectionState) -> bool {
        match self {
            Self::All => true,
            Self::Active => state == ConnectionState::Active,
            Self::Closed => state == ConnectionState::Closed,
            Self::Blocked => state == ConnectionState::Blocked,
            Self::Error => state == ConnectionState::Error,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::All => tr::status_all(),
            Self::Active => tr::active(),
            Self::Closed => tr::closed(),
            Self::Blocked => tr::blocked(),
            Self::Error => tr::failed(),
        }
    }
}

/// Which column the table is sorted by. `Default` keeps the snapshot order
/// (active first, newest first), which is what a live view wants most of the
/// time; clicking a header cycles that column ascending/descending and back.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(in crate::ui) enum ConnSort {
    #[default]
    Default,
    App,
    Target,
    Protocol,
    Rule,
    State,
    DownBytes,
    UpBytes,
    Duration,
}

impl ConnSort {
    /// Text columns read naturally A→Z; numbers and states start largest.
    pub(in crate::ui) fn starts_descending(self) -> bool {
        !matches!(self, Self::App | Self::Target | Self::Protocol | Self::Rule)
    }
}

/// The selected record stays selected while it is still listed (even after
/// re-sorting or changing state) and is dropped once it leaves the view.
pub(in crate::ui) fn live_selection(
    selected: Option<u64>,
    rows: &[&ConnectionRecord],
) -> Option<u64> {
    selected.filter(|id| rows.iter().any(|row| row.id == *id))
}

fn matches_filter(filter: ProtoFilter, protocol: TransportProtocol) -> bool {
    match filter {
        ProtoFilter::All => true,
        ProtoFilter::Tcp => protocol == TransportProtocol::Tcp,
        ProtoFilter::Udp => protocol == TransportProtocol::Udp,
        ProtoFilter::Quic => protocol == TransportProtocol::Quic,
    }
}

pub(super) fn filter_and_sort_rows<'a>(
    records: &'a [ConnectionRecord],
    proto: ProtoFilter,
    state_filter: ConnStateFilter,
    search: &str,
    sort: ConnSort,
    desc: bool,
) -> Vec<&'a ConnectionRecord> {
    let needle = search.trim().to_ascii_lowercase();
    let mut rows: Vec<&ConnectionRecord> = records
        .iter()
        .filter(|row| {
            matches_filter(proto, row.protocol)
                && state_filter.matches(row.state)
                && matches_search(row, &needle)
        })
        .collect();
    if sort == ConnSort::Default {
        if !desc {
            rows.reverse();
        }
        return rows;
    }
    rows.sort_by(|a, b| {
        let ord = match sort {
            ConnSort::Default => std::cmp::Ordering::Equal,
            ConnSort::App => display::process_name(a)
                .to_ascii_lowercase()
                .cmp(&display::process_name(b).to_ascii_lowercase())
                .then(a.id.cmp(&b.id)),
            ConnSort::Target => a
                .dst_host
                .to_ascii_lowercase()
                .cmp(&b.dst_host.to_ascii_lowercase())
                .then(a.dst_port.cmp(&b.dst_port))
                .then(a.id.cmp(&b.id)),
            ConnSort::Protocol => common::transport(a.protocol)
                .cmp(common::transport(b.protocol))
                .then(a.id.cmp(&b.id)),
            ConnSort::Rule => display::rule(a)
                .to_ascii_lowercase()
                .cmp(&display::rule(b).to_ascii_lowercase())
                .then_with(|| {
                    display::action(a)
                        .to_ascii_lowercase()
                        .cmp(&display::action(b).to_ascii_lowercase())
                })
                .then(a.id.cmp(&b.id)),
            ConnSort::State => {
                let rank = |s: ConnectionState| match s {
                    ConnectionState::Active => 0u8,
                    ConnectionState::Blocked => 1,
                    ConnectionState::Error => 2,
                    ConnectionState::Closed => 3,
                };
                rank(a.state).cmp(&rank(b.state)).then(a.id.cmp(&b.id))
            }
            ConnSort::DownBytes => a.down_bytes.cmp(&b.down_bytes).then(a.id.cmp(&b.id)),
            ConnSort::UpBytes => a.up_bytes.cmp(&b.up_bytes).then(a.id.cmp(&b.id)),
            ConnSort::Duration => a.lifetime_ms.cmp(&b.lifetime_ms).then(a.id.cmp(&b.id)),
        };
        if desc {
            ord.reverse()
        } else {
            ord
        }
    });
    rows
}

const MAX_SEEN_PROXY_NAMES: usize = 2048;

/// Names for every proxy id a record can carry: the current profile's, plus
/// recently seen ids retained up to [`MAX_SEEN_PROXY_NAMES`].
pub(in crate::ui) fn proxy_names(app: &ProxyFilterApp) -> display::ProxyNames {
    let cfg = app.core.config.read();
    let mut seen = app.seen_proxy_names.borrow_mut();
    let live_count = cfg.proxies.len() + cfg.proxy_groups.len() + cfg.proxy_chains.len();
    if seen.len() > MAX_SEEN_PROXY_NAMES.max(live_count) {
        let live: std::collections::HashSet<&str> = cfg
            .proxies
            .iter()
            .map(|p| p.id.as_str())
            .chain(cfg.proxy_groups.iter().map(|g| g.id.as_str()))
            .chain(cfg.proxy_chains.iter().map(|c| c.id.as_str()))
            .collect();
        seen.retain(|id, _| live.contains(id.as_str()));
    }
    let current = cfg
        .proxies
        .iter()
        .map(|p| (&p.id, &p.name))
        .chain(cfg.proxy_groups.iter().map(|g| (&g.id, &g.name)))
        .chain(cfg.proxy_chains.iter().map(|c| (&c.id, &c.name)))
        .filter(|(_, name)| !name.trim().is_empty());
    for (id, name) in current {
        if seen.get(id) != Some(name) {
            seen.insert(id.clone(), name.clone());
        }
    }
    seen.clone()
}

fn matches_search(row: &ConnectionRecord, needle: &str) -> bool {
    if needle.is_empty() {
        return true;
    }
    row.process_name.to_ascii_lowercase().contains(needle)
        || display::process_name(row)
            .to_ascii_lowercase()
            .contains(needle)
        || row.dst_host.to_ascii_lowercase().contains(needle)
        || row.dst_port.to_string().contains(needle)
        || display::rule(row).to_ascii_lowercase().contains(needle)
        || display::action(row).to_ascii_lowercase().contains(needle)
}

/// The rows the table shows right now: the live or frozen snapshot after
/// protocol, state and search filters, in the chosen order.
pub(in crate::ui) fn visible<'a>(app: &'a ProxyFilterApp, cx: &App) -> Vec<&'a ConnectionRecord> {
    let search = app.conn_search.text(cx);
    filter_and_sort_rows(
        &shown_snapshot(app).recent_connections,
        app.proto_filter,
        app.conn_state_filter,
        &search,
        app.conn_sort,
        app.conn_sort_desc,
    )
}

/// The snapshot on screen: frozen while paused, live otherwise.
pub(in crate::ui) fn shown_snapshot(app: &ProxyFilterApp) -> &TelemetrySnapshot {
    if app.conn_paused {
        app.conn_frozen.as_ref().unwrap_or(&app.snapshot)
    } else {
        &app.snapshot
    }
}

impl ProxyFilterApp {
    pub(in crate::ui) fn retain_connections(&mut self, cx: &App) {
        if self.conn_batch.is_empty() && self.conn_selected.is_none() {
            return;
        }
        let ids = batch_bar::visible_ids(self, cx);
        self.conn_batch.retain_visible(&ids);
        self.conn_selected = self.conn_selected.filter(|id| ids.contains(id));
        self.sync_conn_hold();
    }
}
