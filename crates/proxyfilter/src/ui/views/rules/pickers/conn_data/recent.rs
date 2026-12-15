//! 「本程序最近连接」 rows from the read-only runtime snapshot.
use super::{app_term, cap_name, host_term, PickedConn, PickedKey};
use crate::i18n::rules::pickers as tr;
use crate::ui::views::connections::display;
use proxyfilter_core::ConnectionRecord;

/// One row, already formatted for display; `picked` carries the terms.
pub(in crate::ui::views::rules) struct RecentRow {
    pub id: u64,
    pub process_label: String,
    pub host_label: String,
    pub port_label: String,
    pub protocol_label: &'static str,
    /// Masked action text; adapter IDs never reach the picker.
    pub action_label: String,
    pub rule_label: String,
    pub picked: PickedConn,
}

fn recent_matches(row: &ConnectionRecord, needle: &str) -> bool {
    needle.is_empty()
        || row.process_name.to_lowercase().contains(needle)
        || row.dst_host.to_lowercase().contains(needle)
        || row.dst_ip.is_some_and(|ip| ip.to_string().contains(needle))
        || row.dst_port.to_string().contains(needle)
        || row.protocol.label().to_lowercase().contains(needle)
        || row.action_label.to_lowercase().contains(needle)
        || row.rule_name.to_lowercase().contains(needle)
}

fn recent_row(row: &ConnectionRecord) -> RecentRow {
    let app = app_term(row.pid, &row.process_name);
    let host = host_term(&row.dst_host, row.dst_ip);
    let port = (row.dst_port != 0).then_some(row.dst_port);
    let endpoint = display::endpoint(&row.dst_host, row.dst_port);
    let host_label = if row.dst_host.is_empty() {
        row.dst_ip
            .map(|ip| ip.to_string())
            .unwrap_or_else(|| "—".into())
    } else {
        row.dst_host.clone()
    };
    let port_label = if row.dst_port == 0 {
        "—".into()
    } else {
        row.dst_port.to_string()
    };
    let seed_name = cap_name(match &app {
        Some(name) => tr::single_process(name, endpoint),
        None => endpoint,
    });
    RecentRow {
        id: row.id,
        process_label: display::process(row),
        host_label,
        port_label,
        protocol_label: row.protocol.label(),
        action_label: display::action(row).to_owned(),
        rule_label: display::recorded(&row.rule_name).to_owned(),
        picked: PickedConn {
            key: PickedKey::Recent(row.id),
            app_term: app,
            host_term: host,
            port_term: port,
            protocol: row.protocol,
            seed_name,
        },
    }
}

/// Filter the read-only snapshot; at most the snapshot's own 64 rows exist.
pub(in crate::ui::views::rules) fn recent_rows(
    rows: &[ConnectionRecord],
    query: &str,
) -> Vec<RecentRow> {
    let needle = query.trim().to_lowercase();
    rows.iter()
        .filter(|row| recent_matches(row, &needle))
        .map(recent_row)
        .collect()
}
