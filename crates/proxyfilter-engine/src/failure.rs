//! Map an upstream error to the coarse cause shown on a failed connection.

use crate::nic::{NicFamilyMismatch, NicMissingOrOffline};
use proxyfilter_core::mem_log::{MemLogCategory, MemLogLevel, MemoryLogRing};
use proxyfilter_core::FailureReason;
use std::io::ErrorKind;
use std::net::{IpAddr, SocketAddr};

/// Log a dial that failed. A direct dial into the local network fails the same
/// way without this program (Windows Delivery Optimization tries absent
/// neighbours all day), so those are sampled per app instead of filling the log.
pub(crate) fn log_dial_failure(
    logs: &MemoryLogRing,
    app: &str,
    dst: SocketAddr,
    proxied: bool,
    message: String,
) {
    let (level, category) = (MemLogLevel::Error, MemLogCategory::Error);
    if !proxied && is_lan(dst.ip()) {
        logs.push_sampled(level, category, app, message);
    } else {
        logs.push(level, category, app, message);
    }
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
            assert_eq!(count(lan, true), 3, "{lan} through a node");
        }
        assert_eq!(count("119.29.29.29:853", false), 3);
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
}
