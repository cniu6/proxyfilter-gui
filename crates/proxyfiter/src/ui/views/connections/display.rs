//! Presentation only: do not look up processes, addresses or interfaces here.
use crate::ui::tokens::LOG_LINE_LIMIT;
use proxyfiter_core::{format_proxifier_log_line, ConnectionRecord, ConnectionState, RuleAction};
use std::sync::LazyLock;

pub(super) fn endpoint(host: &str, port: u16) -> String {
    if host.contains(':') && !host.starts_with('[') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    }
}

pub(super) fn process_name(row: &ConnectionRecord) -> &str {
    match (row.pid, row.process_name.as_str()) {
        (0, "mixed-client") | (_, "" | "<未知进程>") => "未识别进程",
        (_, name) => name,
    }
}

pub(super) fn process(row: &ConnectionRecord) -> String {
    let name = process_name(row);
    if row.pid == 0 {
        name.to_owned()
    } else {
        format!("{name} · PID {}", row.pid)
    }
}

pub(super) fn state_label(state: ConnectionState) -> &'static str {
    match state {
        ConnectionState::Active => "活跃",
        ConnectionState::Closed => "已关闭",
        ConnectionState::Blocked => "已阻断",
        ConnectionState::Error => "失败",
    }
}

/// Truncate rather than rounding a 59.999 s observation up to 60 seconds.
pub(super) fn elapsed(ms: u64) -> String {
    match ms {
        0..=999 => format!("{ms} ms"),
        1_000..=59_999 => format!("{}.{:02} 秒", ms / 1_000, ms / 10 % 100),
        60_000..=3_599_999 => format!("{}分{:02}秒", ms / 60_000, ms / 1_000 % 60),
        3_600_000..=86_399_999 => format!("{}时{:02}分", ms / 3_600_000, ms / 60_000 % 60),
        _ => format!("{}天{:02}时", ms / 86_400_000, ms / 3_600_000 % 24),
    }
}

// The engines report outbound setup, not a packet round trip.
pub(super) fn setup(ms: u32) -> String {
    if ms == 0 {
        "未记录或不足 1 ms".into()
    } else {
        format!("{ms} ms")
    }
}

pub(super) fn recorded(text: &str) -> &str {
    if text.is_empty() {
        "未记录"
    } else {
        text
    }
}

/// Records store a formatted action, not a RuleAction. Derive its prefix from
/// the same formatter as Mixed, even if the store truncated a long adapter ID.
pub(super) fn action(row: &ConnectionRecord) -> &str {
    static NIC_PREFIX: LazyLock<String> =
        LazyLock::new(|| RuleAction::DirectNic(String::new()).summary());
    if row.action_label.starts_with(NIC_PREFIX.as_str()) {
        "指定网卡直连"
    } else {
        recorded(&row.action_label)
    }
}

/// Only fields already represented by the table, with the precise timings.
/// Never derive an error from a rule name or include a local source address.
pub(super) fn details(row: &ConnectionRecord) -> Vec<(&'static str, String)> {
    let mut fields = vec![
        ("应用", process(row)),
        ("目标", endpoint(&row.dst_host, row.dst_port)),
        (
            "协议 / 引擎",
            format!(
                "{} · {}",
                row.protocol.label(),
                row.engine_used.short_name()
            ),
        ),
        ("动作", action(row).to_owned()),
        ("规则或策略说明", recorded(&row.rule_name).to_owned()),
        ("持续时长", format!("{} ms", row.lifetime_ms)),
        ("建立耗时", setup(row.rtt_ms)),
        (
            "下行 / 上行",
            format!("{} B / {} B", row.down_bytes, row.up_bytes),
        ),
    ];
    if row.state == ConnectionState::Error {
        fields.push(("失败原因", "未记录具体原因".into()));
    }
    fields
}

/// Called only in log mode. Normalize the process and action before using the
/// single-line formatter. A matching substring in the rule or target must stay.
pub(super) fn logs(rows: &[&ConnectionRecord]) -> Vec<String> {
    rows.iter()
        .take(LOG_LINE_LIMIT)
        .map(|&row| {
            let label = action(row);
            if row.process_name == "<未知进程>" || label != row.action_label {
                let mut normalized = row.clone();
                process_name(row).clone_into(&mut normalized.process_name);
                label.clone_into(&mut normalized.action_label);
                format_proxifier_log_line(&normalized)
            } else {
                format_proxifier_log_line(row)
            }
        })
        .collect()
}
