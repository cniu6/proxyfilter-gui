//! Desktop display helpers for policy and telemetry.
use proxyfiter_core::RuleAction;
use std::sync::LazyLock;

/// Hide adapter IDs in both policy previews and recorded (possibly truncated)
/// actions. Apply only to the action, never to a rule name or a complete log.
pub fn action_label(label: &str) -> &str {
    static NIC_PREFIX: LazyLock<String> =
        LazyLock::new(|| RuleAction::DirectNic(String::new()).summary());
    if label.starts_with(NIC_PREFIX.as_str()) {
        "指定网卡直连"
    } else {
        label
    }
}

/// Human-readable payload byte total, with IEC units from KiB onward.
pub fn format_bytes(bytes: u64) -> String {
    let mut value = bytes as f64;
    for unit in ["B", "KiB", "MiB", "GiB", "TiB", "PiB", "EiB"] {
        if value < 1024. {
            return if unit == "B" {
                format!("{bytes} B")
            } else {
                format!("{value:.1} {unit}")
            };
        }
        value /= 1024.;
    }
    unreachable!("a u64 byte count is under 16 EiB")
}

/// Throughput values are measured in bytes per second.
pub fn format_bps(bytes_per_second: u64) -> String {
    format!("{}/s", format_bytes(bytes_per_second))
}

/// Display rule evaluation time at an appropriate SI scale. An empty sample
/// has no duration to display and is identified by the caller.
pub fn format_duration_ns(ns: u64) -> String {
    match ns {
        0..=999 => format!("{ns} ns"),
        1_000..=999_999 => format!("{:.2} µs", ns as f64 / 1_000.),
        _ => format!("{:.2} ms", ns as f64 / 1_000_000.),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rule_time_uses_decimal_thresholds() {
        assert_eq!(format_duration_ns(999), "999 ns");
        assert_eq!(format_duration_ns(1_000), "1.00 µs");
        assert_eq!(format_duration_ns(107_200), "107.20 µs");
        assert_eq!(format_duration_ns(1_000_000), "1.00 ms");
        assert_eq!(format_duration_ns(1_250_000), "1.25 ms");
    }

    #[test]
    fn payload_units_match_the_chart_scale() {
        assert_eq!(format_bps(0), "0 B/s");
        assert_eq!(format_bps(1536), "1.5 KiB/s");
        assert_eq!(format_bytes(1 << 20), "1.0 MiB");
        assert_eq!(format_bytes(u64::MAX), "16.0 EiB");
    }
}
