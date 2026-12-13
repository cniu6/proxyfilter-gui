use crate::model::{ConnectionRecord, ConnectionState};
use std::borrow::Cow;

fn breaks_line(ch: char) -> bool {
    ch.is_control() || matches!(ch, '\u{2028}' | '\u{2029}')
}

// Copy long inputs into new allocations so a short truncated slice cannot pin
// a large peer-controlled request. Control characters must not forge log rows.
pub(super) fn bound_text(text: &mut String, bytes: usize) {
    text.truncate(text.floor_char_boundary(bytes));
    if text.contains(breaks_line) {
        *text = text.replace(breaks_line, " ");
    }
    if text.capacity() > bytes {
        text.shrink_to_fit();
    }
}

pub(super) fn bound_record(row: &mut ConnectionRecord) {
    if row.process_name.is_empty() {
        row.process_name = super::UNKNOWN_PROCESS.to_owned();
    }
    for text in [
        &mut row.process_name,
        &mut row.src_addr,
        &mut row.dst_host,
        &mut row.rule_name,
        &mut row.action_label,
        &mut row.nic_name,
    ] {
        bound_text(text, 512);
    }
    bound_text(&mut row.process_path, 1024);
}

// Public callers may pass a record that did not go through the bounded store.
fn field(text: &str) -> Cow<'_, str> {
    let text = &text[..text.floor_char_boundary(512)];
    if text.contains(breaks_line) {
        Cow::Owned(text.replace(breaks_line, " "))
    } else {
        Cow::Borrowed(text)
    }
}

/// Presentation-only labels, resolved in the caller's locale. The action must
/// already be redacted when the caller's policy hides interface identifiers.
pub struct ConnectionLogLabels<'a> {
    pub process: &'a str,
    pub protocol: &'a str,
    pub state: &'a str,
    pub action: &'a str,
    pub rule: &'a str,
    pub milliseconds: &'a str,
}

/// Formats one connection as a single UTC log line using the original labels.
pub fn format_proxifier_log_line(c: &ConnectionRecord) -> String {
    let process = match (c.pid, c.process_name.as_str()) {
        (0, "mixed-client") | (_, "") => "未识别进程",
        (_, name) => name,
    };
    let state = match c.state {
        ConnectionState::Active => "活跃",
        ConnectionState::Closed => "已关闭",
        ConnectionState::Blocked => "已阻断",
        ConnectionState::Error => "失败",
    };
    format_connection_log(
        c,
        ConnectionLogLabels {
            process,
            protocol: c.protocol.label(),
            state,
            action: &c.action_label,
            rule: &c.rule_name,
            milliseconds: "毫秒",
        },
    )
}

/// Emits a single bounded UTC line. Never includes a process path, local source
/// address or interface field. Sanitize each display value, not the finished line.
pub fn format_connection_log(c: &ConnectionRecord, labels: ConnectionLogLabels<'_>) -> String {
    let secs = (c.timestamp_ms / 1000) % 86400;
    let (hh, mm, ss) = (secs / 3600, secs / 60 % 60, secs % 60);
    let host = field(&c.dst_host);
    let host = if host.contains(':') && !host.starts_with('[') {
        Cow::Owned(format!("[{host}]"))
    } else {
        host
    };
    format!(
        "[{hh:02}:{mm:02}:{ss:02}] {} · {} {host}:{} · {} · {} [{}] · ↑ {} B ↓ {} B · {} {}",
        field(labels.process),
        field(labels.protocol),
        c.dst_port,
        field(labels.state),
        field(labels.action),
        field(labels.rule),
        c.up_bytes,
        c.down_bytes,
        c.lifetime_ms,
        field(labels.milliseconds),
    )
}
