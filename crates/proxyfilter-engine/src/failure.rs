//! Map an upstream error to the coarse cause shown on a failed connection.

use crate::nic::{NicFamilyMismatch, NicMissingOrOffline};
use proxyfilter_core::FailureReason;
use std::io::ErrorKind;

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
