//! Map an upstream error to the coarse cause shown on a failed connection.

use crate::nic::{NicFamilyMismatch, NicMissingOrOffline};
use proxyfilter_core::mem_log::{MemLogCategory, MemLogLevel, MemoryLogRing};
use proxyfilter_core::{FailureReason, RuleAction};
use std::io::ErrorKind;
use std::net::{IpAddr, SocketAddr};

/// Sampling window for repeated non-LAN / proxied dial failure bursts (30 seconds).
pub(crate) const BURST_LOG_WINDOW_MS: u64 = 30_000;
/// Sampling window for repeated `dns-guard` interceptions (30 seconds).
pub(crate) const DNS_GUARD_LOG_WINDOW_MS: u64 = 30_000;

/// Stable compact route tag appended to dial failure logs.
pub(crate) fn route_tag(action: &RuleAction) -> &'static str {
    match action {
        RuleAction::Direct => "direct",
        RuleAction::DirectNic(_) => "nic",
        RuleAction::Proxy(_) => "proxy",
        RuleAction::Block => "block",
        RuleAction::AdaptiveGroup { .. } => "group",
    }
}

/// Log a dial that failed. A direct dial into the local network fails the same
/// way without this program (Windows Delivery Optimization tries absent
/// neighbours all day), so those are sampled per app over 10 minutes. Non-LAN
/// and proxied failures are sampled over 30 seconds per `(app, route, reason)`
/// so outages remain visible without flooding the in-memory ring buffer.
#[cfg(test)]
pub(crate) fn log_dial_failure(
    logs: &MemoryLogRing,
    app: &str,
    dst: SocketAddr,
    proxied: bool,
    message: String,
) {
    let route = if proxied { "proxy" } else { "direct" };
    log_dial_failure_with(
        logs,
        app,
        dst,
        route,
        proxied,
        FailureReason::Other,
        message,
    );
}

/// Variant of [`log_dial_failure`] carrying an explicit route tag and
/// classified [`FailureReason`] for finer burst deduplication.
pub(crate) fn log_dial_failure_with(
    logs: &MemoryLogRing,
    app: &str,
    dst: SocketAddr,
    route: &str,
    proxied: bool,
    reason: FailureReason,
    message: String,
) {
    let (level, category) = (MemLogLevel::Error, MemLogCategory::Error);
    if !proxied && is_lan(dst.ip()) {
        logs.push_sampled(level, category, app, message);
    } else {
        let key = format!("dial:{app}:{route}:{reason:?}");
        logs.push_sampled_within(level, category, key, app, message, BURST_LOG_WINDOW_MS);
    }
}

/// Log a `dns-guard` interception with 30-second sampling keyed per `(app, reason)`.
pub(crate) fn log_dns_guard(
    logs: &MemoryLogRing,
    app: &str,
    kind: &str,
    dst: SocketAddr,
    reason: &str,
) {
    let key = format!("dns-guard:{app}:{reason}");
    logs.push_sampled_within(
        MemLogLevel::Warn,
        MemLogCategory::Bypass,
        key,
        "dns-guard",
        format!("Blocked {kind} DNS query ({app}) -> {dst}: {reason}"),
        DNS_GUARD_LOG_WINDOW_MS,
    );
}

fn is_lan(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(v4) => v4.is_private() || v4.is_link_local(),
        // Unique local (fc00::/7) and link local (fe80::/10).
        IpAddr::V6(v6) => {
            let head = v6.segments()[0];
            head & 0xfe00 == 0xfc00 || head & 0xffc0 == 0xfe80
        }
    }
}

/// Classify an upstream dial or relay error. `proxied` says whether the flow
/// went through a proxy node, so a non-I/O failure there is the proxy's answer.
pub(crate) fn classify(err: &anyhow::Error, proxied: bool) -> FailureReason {
    for cause in err.chain() {
        if cause.is::<NicMissingOrOffline>() {
            return FailureReason::NicMissing;
        }
        if cause.is::<NicFamilyMismatch>() {
            return FailureReason::NicFamily;
        }
        if cause.is::<tokio::time::error::Elapsed>() {
            return FailureReason::Timeout;
        }
        if let Some(io) = cause.downcast_ref::<std::io::Error>() {
            return io_reason(io.kind());
        }
    }
    if proxied {
        FailureReason::ProxyRejected
    } else {
        FailureReason::Other
    }
}

/// Classify a plain I/O error from a relay.
pub(crate) fn io_reason(kind: ErrorKind) -> FailureReason {
    match kind {
        ErrorKind::ConnectionRefused => FailureReason::Refused,
        ErrorKind::TimedOut | ErrorKind::WouldBlock => FailureReason::Timeout,
        ErrorKind::ConnectionReset
        | ErrorKind::ConnectionAborted
        | ErrorKind::BrokenPipe
        | ErrorKind::UnexpectedEof
        | ErrorKind::NotConnected => FailureReason::Reset,
        ErrorKind::HostUnreachable | ErrorKind::NetworkUnreachable => FailureReason::Refused,
        _ => FailureReason::Other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeated_direct_failures_on_the_lan_add_one_line() {
        let count = |dst: &str, proxied: bool| {
            let logs = MemoryLogRing::default();
            for _ in 0..3 {
                log_dial_failure(&logs, "a.exe", dst.parse().unwrap(), proxied, "x".into());
            }
            logs.snapshot("", None, 10).total_recorded
        };
        for lan in ["10.25.100.216:7680", "172.16.27.13:7680", "[fe80::1]:7680"] {
            assert_eq!(count(lan, false), 1, "{lan}");
            assert_eq!(count(lan, true), 1, "{lan} through a node");
        }
        assert_eq!(count("119.29.29.29:853", false), 1);
    }

    #[test]
    fn causes_survive_context_layers() {
        let nic = anyhow::Error::new(NicMissingOrOffline("gone")).context("dial");
        assert_eq!(classify(&nic, false), FailureReason::NicMissing);
        let refused = anyhow::Error::new(std::io::Error::from(ErrorKind::ConnectionRefused))
            .context("connect");
        assert_eq!(classify(&refused, true), FailureReason::Refused);
        let handshake = anyhow::anyhow!("SOCKS5 reply 5");
        assert_eq!(classify(&handshake, true), FailureReason::ProxyRejected);
        assert_eq!(classify(&handshake, false), FailureReason::Other);
    }

    #[test]
    fn non_lan_and_dns_guard_bursts_sample_per_route_and_reason() {
        let logs = MemoryLogRing::default();
        let wan: SocketAddr = "142.251.152.119:443".parse().unwrap();
        for _ in 0..5 {
            log_dial_failure_with(
                &logs,
                "chrome.exe",
                wan,
                "direct",
                false,
                FailureReason::Timeout,
                "dial timeout".into(),
            );
        }
        // Distinct route or reason starts its own sampling bucket.
        log_dial_failure_with(
            &logs,
            "chrome.exe",
            wan,
            "proxy",
            true,
            FailureReason::Timeout,
            "proxy timeout".into(),
        );
        log_dial_failure_with(
            &logs,
            "chrome.exe",
            wan,
            "direct",
            false,
            FailureReason::Refused,
            "direct refused".into(),
        );
        assert_eq!(logs.snapshot("", None, 20).total_recorded, 3);

        let dns_logs = MemoryLogRing::default();
        let dns_dst: SocketAddr = "1.1.1.1:53".parse().unwrap();
        for _ in 0..5 {
            log_dns_guard(
                &dns_logs,
                "baocode.exe",
                "UDP",
                dns_dst,
                "dns-question-loop",
            );
        }
        log_dns_guard(
            &dns_logs,
            "Antigravity.exe",
            "UDP",
            dns_dst,
            "dns-question-loop",
        );
        let snap = dns_logs.snapshot("", None, 20);
        assert_eq!(snap.total_recorded, 2);
        assert!(snap.entries.iter().all(|e| e.target == "dns-guard"));
    }
}
