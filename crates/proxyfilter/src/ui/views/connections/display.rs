//! Presentation only: do not look up processes, addresses or interfaces here.
use super::{common, tr};
use crate::ui::tokens::LOG_LINE_LIMIT;
use proxyfilter_core::telemetry::{format_connection_log, ConnectionLogLabels, UNKNOWN_PROCESS};
use proxyfilter_core::{ConnectionRecord, ConnectionState, FailureReason};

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

/// The action with the proxy's name in place of its internal id, when the
/// node, group or chain still exists.
pub(in crate::ui) fn action_named(row: &ConnectionRecord, names: &ProxyNames) -> String {
    crate::format::proxy_id(&row.action_label)
        .and_then(|id| names.get(id))
        .map(tr::via_proxy)
        .unwrap_or_else(|| action(row))
}

/// Display names of proxies, groups and chains by id.
pub(in crate::ui) type ProxyNames = std::collections::HashMap<String, String>;

/// Only fields already represented by the table, with the precise timings.
/// Never derive an error from a rule name or include a local source address.
pub(super) fn details(row: &ConnectionRecord) -> Vec<(&'static str, String)> {
    // Under a host name the address it connects to is still worth seeing.
    let mut target = endpoint(&row.dst_host, row.dst_port);
    if let Some(ip) = row.dst_ip.filter(|ip| ip.to_string() != row.dst_host) {
        target = format!("{target} ({ip})");
    }
    let mut fields = vec![
        (tr::app(), process(row)),
        (tr::target(), target),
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
        (tr::duration(), elapsed(row.lifetime_ms)),
        (tr::setup(), setup(row.rtt_ms)),
        (
            tr::traffic(),
            format!(
                "{} / {}",
                crate::format::format_bytes(row.down_bytes),
                crate::format::format_bytes(row.up_bytes)
            ),
        ),
    ];
    if row.state == ConnectionState::Error {
        fields.push((tr::error(), failure(row.failure).into()));
    }
    fields
}

pub(in crate::ui) fn failure(reason: Option<FailureReason>) -> &'static str {
    match reason {
        None => tr::unknown_reason(),
        Some(FailureReason::NicMissing) => tr::reason_nic_missing(),
        Some(FailureReason::NicFamily) => tr::reason_nic_family(),
        Some(FailureReason::Refused) => tr::reason_refused(),
        Some(FailureReason::Timeout) => tr::reason_timeout(),
        Some(FailureReason::Reset) => tr::reason_reset(),
        Some(FailureReason::Resolve) => tr::reason_resolve(),
        Some(FailureReason::ProxyRejected) => tr::reason_proxy(),
        Some(FailureReason::Other) => tr::reason_other(),
    }
}

/// The record's time on this computer's clock.
fn clock(timestamp_ms: u64) -> String {
    i64::try_from(timestamp_ms)
        .ok()
        .and_then(chrono::DateTime::from_timestamp_millis)
        .map(|at| {
            at.with_timezone(&chrono::Local)
                .format("%H:%M:%S")
                .to_string()
        })
        .unwrap_or_default()
}

/// Format one connection record as a localized, redacted single-line log string.
pub(super) fn log_line(row: &ConnectionRecord, names: &ProxyNames) -> String {
    let action = action_named(row, names);
    let rule = rule(row);
    // A failed line says why, when the engine recorded it.
    let state = match row.failure {
        Some(reason) => format!("{} ({})", state_label(row.state), failure(Some(reason))),
        None => state_label(row.state).to_owned(),
    };
    let time = clock(row.timestamp_ms);
    format_connection_log(
        row,
        ConnectionLogLabels {
            time: &time,
            process: process_name(row),
            protocol: common::transport(row.protocol),
            state: &state,
            action: &action,
            rule: &rule,
            milliseconds: tr::milliseconds(),
        },
    )
}

/// Use exactly the same labels as the table and sanitize them before formatting.
pub(super) fn logs(rows: &[&ConnectionRecord], names: &ProxyNames) -> Vec<String> {
    rows.iter()
        .take(LOG_LINE_LIMIT)
        .map(|&row| log_line(row, names))
        .collect()
}
