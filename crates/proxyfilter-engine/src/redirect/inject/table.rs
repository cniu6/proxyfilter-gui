//! What the hook announced, until the connection itself arrives at the relay.

use super::protocol::Request;
use parking_lot::Mutex;
use std::collections::HashMap;
use std::net::SocketAddr;
use std::time::{Duration, Instant};

/// How long an announced connection has to reach the relay.
const KEEP: Duration = Duration::from_secs(30);
const MAX_PENDING: usize = 4096;

struct Pending {
    pid: u32,
    dst: SocketAddr,
    at: Instant,
}

/// Announced connections by the address family and port they will come from.
#[derive(Default)]
pub(super) struct Table(Mutex<HashMap<(bool, u16), Pending>>);

impl Table {
    pub(super) fn announce(&self, request: Request) {
        let mut map = self.0.lock();
        if map.len() >= MAX_PENDING {
            map.retain(|_, p| p.at.elapsed() < KEEP);
            if map.len() >= MAX_PENDING {
                return;
            }
        }
        map.insert(
            (request.dst.is_ipv6(), request.src_port),
            Pending {
                pid: request.pid,
                dst: request.dst,
                at: Instant::now(),
            },
        );
    }

    /// The process and destination of the connection from `peer`, once.
    pub(super) fn take(&self, peer: SocketAddr) -> Option<(u32, SocketAddr)> {
        let key = (peer.ip().to_canonical().is_ipv6(), peer.port());
        let pending = self.0.lock().remove(&key)?;
        (pending.at.elapsed() < KEEP).then_some((pending.pid, pending.dst))
    }
}

/// The relay ports a redirect points at; 0 when a family has no listener.
#[derive(Clone, Copy)]
pub(super) struct Ports {
    pub v4: u16,
    pub v6: u16,
}

impl Ports {
    pub(super) fn for_dst(self, dst: SocketAddr) -> Option<u16> {
        let port = if dst.is_ipv6() { self.v6 } else { self.v4 };
        (port != 0).then_some(port)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_announcement_is_used_once_and_by_its_own_family() {
        let table = Table::default();
        table.announce(Request {
            pid: 7,
            src_port: 50000,
            dst: "203.0.113.7:443".parse().unwrap(),
        });
        assert!(table.take("[::1]:50000".parse().unwrap()).is_none());
        // A dual-stack socket's IPv4 peer is reported as mapped.
        let got = table.take("[::ffff:127.0.0.1]:50000".parse().unwrap());
        assert_eq!(got, Some((7, "203.0.113.7:443".parse().unwrap())));
        assert!(table.take("127.0.0.1:50000".parse().unwrap()).is_none());
    }

    #[test]
    fn a_family_without_a_listener_gets_no_port() {
        let ports = Ports { v4: 1, v6: 0 };
        assert_eq!(ports.for_dst("192.0.2.1:1".parse().unwrap()), Some(1));
        assert_eq!(ports.for_dst("[2001:db8::1]:1".parse().unwrap()), None);
    }
}
