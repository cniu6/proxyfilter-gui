//! Where a connection really comes from, and how many each place may hold.
//!
//! A loopback address says only that the last hop is on this computer. A proxy
//! running here, this program's own ports included, dials loopback on behalf
//! of whoever uses it, so its connections are not trusted as this computer's.

use super::auth::source;
use hyper::header::HeaderMap;
use parking_lot::Mutex;
use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;

/// Whether the program at the other end of `(peer, here)` relays for others.
pub(super) type Relayed = fn(SocketAddr, SocketAddr) -> bool;

/// Connections kept for browsers on this computer. No other device can use
/// them up.
const MAX_LOCAL: usize = 32;
/// Connections of all other devices together, and of a single one.
const MAX_REMOTE: usize = 48;
const MAX_PER_DEVICE: usize = 24;

/// The system's socket table names the program that opened the connection.
/// Fails closed when the peer cannot be resolved so an unknown loopback peer
/// is never promoted to a trusted local browser.
pub(super) fn relayed_by_proxy(peer: SocketAddr, here: SocketAddr) -> bool {
    proxyfilter_engine::lookup_tcp_peer(peer, here)
        .is_none_or(|owner| owner.pid == std::process::id() || owner.is_proxy_core)
}

/// Headers a reverse proxy adds to say it is asking for somebody else.
pub(super) fn names_a_relay(headers: &HeaderMap) -> bool {
    ["forwarded", "x-forwarded-for", "x-real-ip", "via"]
        .iter()
        .any(|name| headers.contains_key(*name))
}

/// `peer`, or the unspecified address when it is loopback only because a proxy
/// on this computer made the connection.
pub(super) fn of(peer: IpAddr, relayed: impl FnOnce() -> bool) -> IpAddr {
    let peer = peer.to_canonical();
    if peer.is_loopback() && relayed() {
        return Ipv4Addr::UNSPECIFIED.into();
    }
    peer
}

/// Open connections by the device that made them.
#[derive(Default)]
pub(super) struct Slots(Mutex<HashMap<IpAddr, usize>>);

/// Gives its place back when dropped.
pub(super) struct Slot {
    slots: Arc<Slots>,
    from: IpAddr,
}

impl Slots {
    pub(super) fn take(self: &Arc<Self>, peer: IpAddr, relayed: bool) -> Option<Slot> {
        let effective = of(peer, || relayed);
        let local = effective.is_loopback();
        let from = if local {
            Ipv4Addr::LOCALHOST.into()
        } else {
            source(effective)
        };
        let mut open = self.0.lock();
        let own = open.get(&from).copied().unwrap_or(0);
        let free = if local {
            own < MAX_LOCAL
        } else {
            let remote: usize = open
                .iter()
                .filter(|(ip, _)| !ip.is_loopback())
                .map(|(_, count)| count)
                .sum();
            own < MAX_PER_DEVICE && remote < MAX_REMOTE
        };
        if !free {
            return None;
        }
        open.insert(from, own + 1);
        drop(open);
        Some(Slot {
            slots: self.clone(),
            from,
        })
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        let mut open = self.slots.0.lock();
        if let Some(count) = open.get_mut(&self.from) {
            *count -= 1;
            if *count == 0 {
                open.remove(&self.from);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_relayed_loopback_connection_is_nobody_on_this_computer() {
        let ip = |text: &str| text.parse::<IpAddr>().unwrap();
        for loopback in ["127.0.0.1", "127.3.2.1", "::1", "::ffff:127.0.0.1"] {
            assert!(of(ip(loopback), || false).is_loopback(), "{loopback}");
            assert_eq!(of(ip(loopback), || true), ip("0.0.0.0"), "{loopback}");
        }
        assert_eq!(of(ip("192.168.1.9"), || true), ip("192.168.1.9"));
    }

    /// This program's own proxy ports dial from the process the console is in.
    #[test]
    fn a_connection_this_program_made_counts_as_relayed() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let here = listener.local_addr().unwrap();
        let _client = std::net::TcpStream::connect(here).unwrap();
        let (_accepted, peer) = listener.accept().unwrap();
        assert!(relayed_by_proxy(peer, here));
    }

    #[test]
    fn unknown_socket_peer_fails_closed_as_relayed() {
        let peer: SocketAddr = "127.0.0.1:1".parse().unwrap();
        let here: SocketAddr = "127.0.0.1:2".parse().unwrap();
        assert!(relayed_by_proxy(peer, here));
    }

    #[test]
    fn other_devices_cannot_use_up_the_connections_of_this_computer() {
        let slots = Arc::new(Slots::default());
        let device = |n: u8| IpAddr::from([192, 168, 1, n]);
        let mut held: Vec<Slot> = Vec::new();
        for n in 1..=4 {
            held.extend((0..100).map_while(|_| slots.take(device(n), false)));
        }
        assert_eq!(held.len(), MAX_REMOTE);
        assert!(slots.take(device(9), false).is_none());
        let own = slots.take("127.0.0.1".parse().unwrap(), false);
        assert!(own.is_some() && slots.take("::1".parse().unwrap(), false).is_some());
        // One device never holds them all, and closing gives a place back.
        held.truncate(MAX_PER_DEVICE);
        assert!(slots.take(device(1), false).is_none());
        assert!(slots.take(device(2), false).is_some());
        held.pop();
        assert!(slots.take(device(1), false).is_some());
        drop((held, own));
        assert!(slots.0.lock().is_empty());
    }

    #[test]
    fn relayed_loopback_connections_use_remote_pool_not_local_pool() {
        let slots = Arc::new(Slots::default());
        let loopback: IpAddr = "127.0.0.1".parse().unwrap();
        let relayed: Vec<Slot> = (0..100).map_while(|_| slots.take(loopback, true)).collect();
        assert_eq!(relayed.len(), MAX_PER_DEVICE);
        let local: Vec<Slot> = (0..100)
            .map_while(|_| slots.take(loopback, false))
            .collect();
        assert_eq!(local.len(), MAX_LOCAL);
        let device = |n: u8| IpAddr::from([192, 168, 1, n]);
        let mut others: Vec<Slot> = Vec::new();
        for n in 1..=3 {
            others.extend((0..100).map_while(|_| slots.take(device(n), false)));
        }
        assert_eq!(relayed.len() + others.len(), MAX_REMOTE);
        drop((relayed, local, others));
        assert!(slots.0.lock().is_empty());
    }
}
