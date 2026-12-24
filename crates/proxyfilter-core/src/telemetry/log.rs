use crate::model::ConnectionRecord;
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
    /// Wall-clock time of the record, in the zone the reader expects.
    pub time: &'a str,
    pub process: &'a str,
    pub protocol: &'a str,
    pub state: &'a str,
    pub action: &'a str,
    pub rule: &'a str,
    pub milliseconds: &'a str,
}

/// Emits a single bounded line. Never includes a process path, local source
/// address or interface field. Sanitize each display value, not the finished line.
pub fn format_connection_log(c: &ConnectionRecord, labels: ConnectionLogLabels<'_>) -> String {
    let host = field(&c.dst_host);
    let host = if host.contains(':') && !host.starts_with('[') {
        Cow::Owned(format!("[{host}]"))
    } else {
        host
    };
    format!(
        "[{}] {} · {} {host}:{} · {} · {} [{}] · ↑ {} B ↓ {} B · {} {}",
        field(labels.time),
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
