use crate::model::{ConnectionRecord, ConnectionState, TransportProtocol};

// Copy long inputs into new allocations so a short truncated slice cannot pin
// a large peer-controlled request. Control characters must not forge log rows.
pub(super) fn bound_text(text: &mut String, bytes: usize) {
    text.truncate(text.floor_char_boundary(bytes));
    if text.contains(char::is_control) {
        *text = text.replace(char::is_control, " ");
    }
    if text.capacity() > bytes {
        text.shrink_to_fit();
    }
}

pub(super) fn bound_record(row: &mut ConnectionRecord) {
    if row.process_name.is_empty() {
        row.process_name = "<未知进程>".to_owned();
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

/// Formats a connection event in Proxifier-style structured log syntax.
pub fn format_proxifier_log_line(c: &ConnectionRecord) -> String {
    let proto_tag = if c.protocol == TransportProtocol::Tcp {
        String::new()
    } else {
        format!(" ({})", c.protocol.label())
    };
    let v6_tag = if c.is_ipv6 { " (IPv6)" } else { "" };
    let secs = (c.timestamp_ms / 1000) % 86400;
    let hh = (secs / 3600) % 24;
    let mm = (secs / 60) % 60;
    let ss = secs % 60;
    let life = if c.lifetime_ms < 1000 {
        "<1 sec".to_string()
    } else {
        format!("{:.1} sec", c.lifetime_ms as f64 / 1000.0)
    };
    match c.state {
        ConnectionState::Blocked => format!(
            "[{hh:02}:{mm:02}:{ss:02}] {} - {}:{}{proto_tag}{v6_tag} matching [{}] : connection blocked",
            c.process_name, c.dst_host, c.dst_port, c.rule_name
        ),
        ConnectionState::Closed => format!(
            "[{hh:02}:{mm:02}:{ss:02}] {} - {}:{}{proto_tag}{v6_tag} close, {}B sent, {}B received, lifetime {life} ({})",
            c.process_name, c.dst_host, c.dst_port, c.up_bytes, c.down_bytes, c.action_label
        ),
        ConnectionState::Active => format!(
            "[{hh:02}:{mm:02}:{ss:02}] {} - {}:{}{proto_tag}{v6_tag} open via {} [{}]",
            c.process_name, c.dst_host, c.dst_port, c.action_label, c.rule_name
        ),
        ConnectionState::Error => format!(
            "[{hh:02}:{mm:02}:{ss:02}] {} - {}:{}{proto_tag}{v6_tag} error [{}]",
            c.process_name, c.dst_host, c.dst_port, c.rule_name
        ),
    }
}
