//! Desktop display helpers for policy and telemetry.
use crate::i18n::{common, connections as tr};
use proxyfilter_core::RuleAction;
use std::sync::LazyLock;

/// Localize only the recorded action field. Legacy summaries originate in core;
/// derive their exact delimiters there, never by searching a translated log.
pub fn action_label(label: &str) -> String {
    static NIC: LazyLock<String> = LazyLock::new(|| RuleAction::DirectNic(String::new()).summary());
    static PROXY: LazyLock<String> = LazyLock::new(|| RuleAction::Proxy(String::new()).summary());
    static DIRECT: LazyLock<String> = LazyLock::new(|| RuleAction::Direct.summary());
    static BLOCK: LazyLock<String> = LazyLock::new(|| RuleAction::Block.summary());
    static GROUP: LazyLock<String> = LazyLock::new(|| {
        RuleAction::AdaptiveGroup {
            candidates: vec![],
            fallback_direct: false,
            max_latency_ms: 0,
        }
        .summary()
    });

    // Never echo the interface identifier, even if the record was truncated.
    if label.starts_with(NIC.trim_end()) {
        return common::direct_nic().to_owned();
    }
    if let Some(id) = label.strip_prefix(PROXY.as_str()) {
        return tr::via_proxy(id);
    }
    if label == DIRECT.as_str() {
        return tr::direct_default().to_owned();
    }
    if matches!(label.strip_prefix(BLOCK.as_str()), Some("" | " (DROP)")) {
        return common::block().to_owned();
    }
    if let Some((prefix, suffix)) = GROUP.split_once('0') {
        if let Some(count) = label
            .strip_prefix(prefix)
            .and_then(|rest| rest.strip_suffix(suffix))
            .and_then(|count| count.parse::<usize>().ok())
        {
            return tr::adaptive(count);
        }
    }
    label.to_owned()
}

/// The proxy id inside a recorded `Proxy` action label, if it is one.
pub fn proxy_id(label: &str) -> Option<&str> {
    static PROXY: LazyLock<String> = LazyLock::new(|| RuleAction::Proxy(String::new()).summary());
    label
        .strip_prefix(PROXY.as_str())
        .filter(|id| !id.is_empty())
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
    fn action_metadata_is_localized_but_user_ids_remain_literal() {
        use crate::i18n::{with_locale, Locale};
        with_locale(Locale::En, || {
            for id in [String::new(), "hidden".repeat(140)] {
                let mut raw = RuleAction::DirectNic(id).summary();
                raw.truncate(512);
                assert_eq!(action_label(&raw), "Direct via interface");
            }
            let proxy = RuleAction::Proxy("指定网卡直连 -> 示例".to_owned());
            assert_eq!(
                action_label(&proxy.summary()),
                "Proxy → 指定网卡直连 -> 示例"
            );
            let group = RuleAction::AdaptiveGroup {
                candidates: vec!["a".to_owned(), "b".to_owned()],
                fallback_direct: false,
                max_latency_ms: 30,
            };
            assert_eq!(action_label(&group.summary()), "Adaptive (nodes: 2)");
            assert_eq!(
                action_label(&RuleAction::Direct.summary()),
                "Direct (default interface)"
            );
            assert_eq!(action_label(&RuleAction::Block.summary()), "Block");
            assert_eq!(action_label("阻断 (DROP)"), "Block");
            assert_eq!(action_label("custom"), "custom");
        });
    }

    #[test]
    fn payload_units_match_the_chart_scale() {
        assert_eq!(format_bps(0), "0 B/s");
        assert_eq!(format_bps(1536), "1.5 KiB/s");
        assert_eq!(format_bytes(1 << 20), "1.0 MiB");
        assert_eq!(format_bytes(u64::MAX), "16.0 EiB");
    }
}
