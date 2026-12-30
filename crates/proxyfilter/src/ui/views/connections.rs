//! Live connection records: one dense, virtualised table of the current
//! snapshot, flat or folded by program, sorted and filtered from its header,
//! with a detail panel for the focused line and an optional plain-text log.
mod batch;
mod batch_bar;
#[cfg(test)]
mod batch_tests;
mod detail;
pub(in crate::ui) mod display;
mod export;
mod history;
mod lines;
mod page;
pub(in crate::ui) mod picks;
mod row_menu;
mod speeds;
pub(in crate::ui) mod table;
#[cfg(test)]
mod tests;
mod view;

pub(in crate::ui) use batch::BatchState;
pub(in crate::ui) use export::export_csv;
pub use page::render;
pub(in crate::ui) use picks::{
    all_open, clear_picks, copy_picks, fold_all, open_pick, step, tick_all, tick_pick, unfold, Step,
};
pub(in crate::ui) use view::{View, ViewKind};

use crate::i18n::{common, connections as tr};
use crate::ui::search::Terms;
use crate::ui::table_prefs::TablePrefs;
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
    Pid,
    Target,
    Protocol,
    Rule,
    State,
    DownRate,
    UpRate,
    DownBytes,
    UpBytes,
    Duration,
}

impl ConnSort {
    /// Column names in the preferences file.
    const KEYS: [(&'static str, Self); 11] = [
        ("app", Self::App),
        ("pid", Self::Pid),
        ("target", Self::Target),
        ("proto", Self::Protocol),
        ("rule", Self::Rule),
        ("state", Self::State),
        ("down_rate", Self::DownRate),
        ("up_rate", Self::UpRate),
        ("down", Self::DownBytes),
        ("up", Self::UpBytes),
        ("time", Self::Duration),
    ];

    pub(in crate::ui) fn key(self) -> Option<&'static str> {
        Self::KEYS.iter().find(|(_, s)| *s == self).map(|(k, _)| *k)
    }

    pub(super) fn from_key(key: &str) -> Self {
        Self::KEYS
            .iter()
            .find(|(k, _)| *k == key)
            .map_or(Self::Default, |(_, s)| *s)
    }

    /// The order chosen last time, and whether it runs downwards.
    pub(in crate::ui) fn saved(tables: &TablePrefs) -> (Self, bool) {
        match tables.sort(table::KEY) {
            Some((key, desc)) if Self::from_key(key) != Self::Default => {
                (Self::from_key(key), desc)
            }
            _ => (Self::Default, true),
        }
    }

    /// Text columns read naturally A→Z; numbers and states start largest.
    pub(in crate::ui) fn starts_descending(self) -> bool {
        !matches!(
            self,
            Self::App | Self::Pid | Self::Target | Self::Protocol | Self::Rule
        )
    }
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
    speed: impl Fn(u64) -> speeds::Speed,
) -> Vec<&'a ConnectionRecord> {
    let terms = Terms::new(search);
    let mut rows: Vec<&ConnectionRecord> = records
        .iter()
        .filter(|row| {
            matches_filter(proto, row.protocol)
                && state_filter.matches(row.state)
                && matches_search(row, &terms)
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
            ConnSort::App => shown_name(a)
                .to_lowercase()
                .cmp(&shown_name(b).to_lowercase())
                .then(a.id.cmp(&b.id)),
            ConnSort::Pid => a.pid.cmp(&b.pid).then(a.id.cmp(&b.id)),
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
            ConnSort::DownRate => speed(a.id)
                .down
                .cmp(&speed(b.id).down)
                .then(a.id.cmp(&b.id)),
            ConnSort::UpRate => speed(a.id).up.cmp(&speed(b.id).up).then(a.id.cmp(&b.id)),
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

/// The name the list shows for a connection's program.
fn shown_name(row: &ConnectionRecord) -> String {
    crate::ui::app_names::title(&row.process_path, display::process_name(row))
}

/// A number finds a process or a port; anything else is looked for in the
/// texts of the row.
fn matches_search(row: &ConnectionRecord, terms: &Terms) -> bool {
    if terms.is_empty() {
        return true;
    }
    let action = display::action(row);
    let rule = display::rule(row);
    let endpoint = display::endpoint(&row.dst_host, row.dst_port);
    let shown = shown_name(row);
    // Rows are listed by host name, and are still found by their address.
    let address = row.dst_ip.map(|ip| ip.to_string()).unwrap_or_default();
    terms.any(|term| {
        if let Ok(number) = term.parse::<u32>() {
            if row.pid == number || u32::from(row.dst_port) == number {
                return true;
            }
        }
        [
            row.process_name.as_str(),
            display::process_name(row),
            &shown,
            &endpoint,
            &address,
            &rule,
            &action,
        ]
        .iter()
        .any(|text| text.to_lowercase().contains(term))
    })
}

/// The rows the list shows right now: the live or frozen snapshot after
/// protocol, state and search filters, in the chosen order.
pub(in crate::ui) fn visible<'a>(app: &'a ProxyFilterApp, cx: &App) -> Vec<&'a ConnectionRecord> {
    let search = app.conn_search.text(cx);
    let mut rows = filter_and_sort_rows(
        &shown_snapshot(app).recent_connections,
        app.proto_filter,
        app.conn_state_filter,
        &search,
        app.conn_sort,
        app.conn_sort_desc,
        |id| app.conn_view.speed(id),
    );
    app.conn_view.keep_order(&mut rows);
    rows
}

/// The snapshot on screen: frozen while rows are ticked or a row menu is
/// open, live otherwise.
pub(in crate::ui) fn shown_snapshot(app: &ProxyFilterApp) -> &TelemetrySnapshot {
    app.conn_frozen.as_ref().unwrap_or(&app.snapshot)
}

impl ProxyFilterApp {
    /// Drop ticks and focus from records that are no longer listed.
    pub(in crate::ui) fn retain_connections(&mut self, cx: &App) {
        if self.conn_batch.is_empty() && self.conn_view.focus.is_none() {
            return;
        }
        let rows = visible(self, cx);
        let ids: Vec<u64> = rows.iter().map(|row| row.id).collect();
        let keep = match &self.conn_view.focus {
            Some(view::Focus::Conn(id)) => ids.contains(id),
            Some(view::Focus::Program(key)) => {
                rows.iter().any(|row| lines::program_key(row) == *key)
            }
            None => true,
        };
        if !keep {
            self.conn_view.focus = None;
        }
        self.conn_batch.retain_visible(&ids);
        self.sync_conn_hold();
    }

    /// Something that decides which rows are listed has changed.
    pub(in crate::ui) fn relist_connections(&mut self, cx: &App) {
        self.conn_view.release_order();
        self.retain_connections(cx);
        self.conn_scroll
            .scroll_to_item(0, gpui_kit::ScrollStrategy::Top);
    }
}
