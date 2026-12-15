//! Presentation only: do not look up processes, addresses or interfaces here.
use super::{common, tr};
use crate::ui::tokens::LOG_LINE_LIMIT;
use proxyfilter_core::telemetry::{format_connection_log, ConnectionLogLabels, UNKNOWN_PROCESS};
use proxyfilter_core::{ConnectionRecord, ConnectionState};

pub(in crate::ui) fn endpoint(host: &str, port: u16) -> String {
    if host.contains(':') && !host.starts_with('[') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    }
}

pub(in crate::ui) fn process_name(row: &ConnectionRecord) -> &str {
    match (row.pid, row.process_name.as_str()) {
        (0, "mixed-client") | (_, "" | UNKNOWN_PROCESS) => common::unknown_process(),
        (_, name) => name,
    }
}

pub(in crate::ui) fn process(row: &ConnectionRecord) -> String {
    let name = process_name(row);
    if row.pid == 0 {
        name.to_owned()
    } else {
        format!("{name} · PID {}", row.pid)
    }
}

pub(in crate::ui) fn state_label(state: ConnectionState) -> &'static str {
    match state {
        ConnectionState::Active => tr::active(),
        ConnectionState::Closed => tr::closed(),
        ConnectionState::Blocked => tr::blocked(),
        ConnectionState::Error => tr::failed(),
    }
}

/// Truncate rather than rounding a 59.999 s observation up to 60 seconds.
pub(super) fn elapsed(ms: u64) -> String {
    match ms {
        0..=999 => format!("{ms} {}", tr::milliseconds()),
        1_000..=59_999 => tr::seconds(format_args!("{}.{:02}", ms / 1_000, ms / 10 % 100)),
        60_000..=3_599_999 => tr::minutes(ms / 60_000, format_args!("{:02}", ms / 1_000 % 60)),
        3_600_000..=86_399_999 => {
            tr::hours(ms / 3_600_000, format_args!("{:02}", ms / 60_000 % 60))
        }
        _ => tr::days(ms / 86_400_000, format_args!("{:02}", ms / 3_600_000 % 24)),
    }
}

// The engines report outbound setup, not a packet round trip.
pub(super) fn setup(ms: u32) -> String {
    if ms == 0 {
        tr::less_than_one_ms().into()
    } else {
        format!("{ms} {}", tr::milliseconds())
    }
}

pub(in crate::ui) fn recorded(text: &str) -> &str {
    if text.is_empty() {
        tr::not_recorded()
    } else {
        text
    }
}

pub(in crate::ui) fn rule(row: &ConnectionRecord) -> String {
    let name = tr::rule_name(row.rule_source, &row.rule_name);
    recorded(name).to_owned()
}

pub(in crate::ui) fn action(row: &ConnectionRecord) -> String {
    if row.action_label.is_empty() {
        tr::not_recorded().to_owned()
    } else {
        crate::format::action_label(&row.action_label)
    }
}

/// Only fields already represented by the table, with the precise timings.
/// Never derive an error from a rule name or include a local source address.
pub(super) fn details(row: &ConnectionRecord) -> Vec<(&'static str, String)> {
    let mut fields = vec![
        (tr::app(), process(row)),
        (tr::target(), endpoint(&row.dst_host, row.dst_port)),
        (
            tr::protocol_engine(),
            format!(
                "{} · {}",
                common::transport(row.protocol),
                crate::ui::mode_label(row.engine_used)
            ),
        ),
        (tr::action(), action(row)),
        (tr::rule_or_policy(), rule(row)),
        (
            tr::duration(),
            format!("{} {}", row.lifetime_ms, tr::milliseconds()),
        ),
        (tr::setup(), setup(row.rtt_ms)),
        (
            tr::traffic(),
            format!("{} B / {} B", row.down_bytes, row.up_bytes),
        ),
    ];
    if row.state == ConnectionState::Error {
        fields.push((tr::error(), tr::unknown_reason().into()));
    }
    fields
}

/// One-line privacy-safe structured summary copied to clipboard on row click.
/// Mirrors `details` / `logs`: never includes raw private NIC identifiers or local IP.
pub(super) fn copy_summary(row: &ConnectionRecord) -> String {
    let clean = |s: &str| -> String {
        s.chars()
            .filter(|c| !matches!(c, '\r' | '\n' | '\0'))
            .take(256)
            .collect()
    };
    format!(
        "[{}] {} | {} {} | {} -> {} | ↑ {} ↓ {} | {}",
        state_label(row.state),
        clean(&process(row)),
        common::transport(row.protocol),
        clean(&endpoint(&row.dst_host, row.dst_port)),
        clean(&rule(row)),
        clean(&action(row)),
        crate::format::format_bytes(row.up_bytes),
        crate::format::format_bytes(row.down_bytes),
        elapsed(row.lifetime_ms),
    )
}

/// Use exactly the same labels as the table and sanitize them before formatting.
pub(super) fn logs(rows: &[&ConnectionRecord]) -> Vec<String> {
    rows.iter()
        .take(LOG_LINE_LIMIT)
        .map(|&row| {
            let action = action(row);
            let rule = rule(row);
            format_connection_log(
                row,
                ConnectionLogLabels {
                    process: process_name(row),
                    protocol: common::transport(row.protocol),
                    state: state_label(row.state),
                    action: &action,
                    rule: &rule,
                    milliseconds: tr::milliseconds(),
                },
            )
        })
        .collect()
}
