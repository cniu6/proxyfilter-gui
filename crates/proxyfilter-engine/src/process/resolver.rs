//! Owner lookups off the packet path.
//!
//! Finding which program owns a socket means reading the kernel socket table
//! and, on Linux and macOS, walking every process's descriptors. That takes
//! milliseconds on a busy host, so it must not run on the TUN stack thread or
//! a relay's async worker. One background thread serves all engines and
//! answers every request that queued up during a scan with the next scan.

use super::RunningProcessInfo;
use proxyfilter_core::TransportProtocol;
use std::net::SocketAddr;
use std::sync::mpsc;
use std::sync::OnceLock;

/// One flow as seen from the application: its own socket is `local`.
pub(crate) type Flow = (TransportProtocol, SocketAddr, SocketAddr);

#[derive(Clone, Copy)]
enum Query {
    Owner(Flow),
    Peer(SocketAddr, SocketAddr),
}

type Done = Box<dyn FnOnce(Option<RunningProcessInfo>) + Send>;

/// Most requests answered by one scan; the rest wait for the next one.
const MAX_BATCH: usize = 512;

fn queue() -> &'static mpsc::Sender<(Query, Done)> {
    static QUEUE: OnceLock<mpsc::Sender<(Query, Done)>> = OnceLock::new();
    QUEUE.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<(Query, Done)>();
        std::thread::Builder::new()
            .name("pf-owner-lookup".into())
            .spawn(move || serve(rx))
            .expect("spawn owner lookup thread");
        tx
    })
}

fn serve(rx: mpsc::Receiver<(Query, Done)>) {
    while let Ok(first) = rx.recv() {
        let mut jobs = vec![first];
        while jobs.len() < MAX_BATCH {
            match rx.try_recv() {
                Ok(job) => jobs.push(job),
                Err(_) => break,
            }
        }
        let queries: Vec<Query> = jobs.iter().map(|(q, _)| *q).collect();
        for ((_, done), owner) in jobs.into_iter().zip(resolve_queries(&queries)) {
            done(owner);
        }
    }
}

#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
fn valid_peer_tuple(peer: SocketAddr, listener: SocketAddr) -> Option<(SocketAddr, SocketAddr)> {
    let peer = SocketAddr::new(peer.ip().to_canonical(), peer.port());
    let listener = SocketAddr::new(listener.ip().to_canonical(), listener.port());
    if !peer.ip().is_loopback()
        || !listener.ip().is_loopback()
        || peer.is_ipv4() != listener.is_ipv4()
        || peer.port() == 0
        || listener.port() == 0
        || peer == listener
    {
        return None;
    }
    Some((peer, listener))
}

fn resolve_queries(queries: &[Query]) -> Vec<Option<RunningProcessInfo>> {
    #[cfg(windows)]
    {
        let mut out: Vec<Option<RunningProcessInfo>> = vec![None; queries.len()];
        let mut tcp_indices = Vec::new();
        let mut tcp_tuples = Vec::new();
        let mut udp_indices = Vec::new();
        let mut udp_locals = Vec::new();
        for (idx, &q) in queries.iter().enumerate() {
            match q {
                Query::Peer(peer, listener) => {
                    if let Some((p, l)) = valid_peer_tuple(peer, listener) {
                        tcp_indices.push(idx);
                        tcp_tuples.push((p, l, false));
                    }
                }
                Query::Owner((proto, local, remote)) => match proto {
                    TransportProtocol::Udp | TransportProtocol::Quic => {
                        let l = SocketAddr::new(local.ip().to_canonical(), local.port());
                        let r = SocketAddr::new(remote.ip().to_canonical(), remote.port());
                        if l.port() != 0 && l.is_ipv4() == r.is_ipv4() {
                            udp_indices.push(idx);
                            udp_locals.push(l);
                        }
                    }
                    _ => {
                        let l = SocketAddr::new(local.ip().to_canonical(), local.port());
                        let r = SocketAddr::new(remote.ip().to_canonical(), remote.port());
                        if l.port() != 0
                            && r.port() != 0
                            && !l.ip().is_unspecified()
                            && !r.ip().is_unspecified()
                            && l.is_ipv4() == r.is_ipv4()
                        {
                            tcp_indices.push(idx);
                            tcp_tuples.push((l, r, true));
                        }
                    }
                },
            }
        }
        if !udp_locals.is_empty() {
            for (idx, info) in udp_indices
                .into_iter()
                .zip(super::windows_udp::lookup_udp_batch(&udp_locals))
            {
                out[idx] = info;
            }
        }
        if !tcp_tuples.is_empty() {
            for (idx, info) in tcp_indices
                .into_iter()
                .zip(super::windows_peer::lookup_tcp_batch(&tcp_tuples))
            {
                out[idx] = info;
            }
        }
        out
    }
    #[cfg(target_os = "linux")]
    {
        let flows: Vec<Option<Flow>> = queries
            .iter()
            .map(|&q| match q {
                Query::Owner(f) => plausible(f).then_some(f),
                Query::Peer(peer, listener) => {
                    valid_peer_tuple(peer, listener).map(|(p, l)| (TransportProtocol::Tcp, p, l))
                }
            })
            .collect();
        let kept: Vec<Flow> = flows.iter().filter_map(|f| *f).collect();
        let mut found =
            super::linux_procfs::owners_batch(std::path::Path::new("/proc"), &kept).into_iter();
        flows
            .into_iter()
            .map(|f| {
                if f.is_some() {
                    found.next().flatten()
                } else {
                    None
                }
            })
            .collect()
    }
    #[cfg(target_os = "macos")]
    {
        let flows: Vec<Option<(super::macos_libproc::SockProto, SocketAddr, SocketAddr)>> = queries
            .iter()
            .map(|&q| match q {
                Query::Owner(f) if plausible(f) => {
                    let proto = match f.0 {
                        TransportProtocol::Udp | TransportProtocol::Quic => {
                            super::macos_libproc::SockProto::Udp
                        }
                        _ => super::macos_libproc::SockProto::Tcp,
                    };
                    Some((proto, f.1, f.2))
                }
                Query::Peer(peer, listener) => valid_peer_tuple(peer, listener)
                    .map(|(p, l)| (super::macos_libproc::SockProto::Tcp, p, l)),
                _ => None,
            })
            .collect();
        let kept: Vec<_> = flows.iter().filter_map(|f| *f).collect();
        let mut found = super::macos_libproc::owners_batch(&kept).into_iter();
        flows
            .into_iter()
            .map(|f| {
                if f.is_some() {
                    found.next().flatten()
                } else {
                    None
                }
            })
            .collect()
    }
    #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
    {
        queries
            .iter()
            .map(|&q| match q {
                Query::Owner(f) => lookup_one(f),
                Query::Peer(peer, listener) => super::lookup_tcp_peer(peer, listener),
            })
            .collect()
    }
}

/// Same answers as calling `lookup_tcp_owner` / `lookup_udp_owner` per flow.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn lookup_batch(flows: &[Flow]) -> Vec<Option<RunningProcessInfo>> {
    let queries: Vec<Query> = flows.iter().copied().map(Query::Owner).collect();
    resolve_queries(&queries)
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn plausible((proto, local, remote): Flow) -> bool {
    let same_family = local.ip().to_canonical().is_ipv4() == remote.ip().to_canonical().is_ipv4();
    let is_dgram = matches!(proto, TransportProtocol::Udp | TransportProtocol::Quic);
    let tcp_ok =
        !remote.ip().is_unspecified() && remote.port() != 0 && !local.ip().is_unspecified();
    local.port() != 0 && same_family && (is_dgram || tcp_ok)
}

#[cfg_attr(
    any(windows, target_os = "linux", target_os = "macos"),
    allow(dead_code)
)]
fn lookup_one((proto, local, remote): Flow) -> Option<RunningProcessInfo> {
    match proto {
        TransportProtocol::Udp | TransportProtocol::Quic => super::lookup_udp_owner(local, remote),
        _ => super::lookup_tcp_owner(local, remote),
    }
}

fn enqueue(query: Query, done: impl FnOnce(Option<RunningProcessInfo>) + Send + 'static) {
    if let Err(mpsc::SendError((query, done))) = queue().send((query, Box::new(done))) {
        let answer = match query {
            Query::Owner(flow) => lookup_one(flow),
            Query::Peer(peer, listener) => super::lookup_tcp_peer(peer, listener),
        };
        done(answer);
    }
}

/// Queue a lookup; `done` runs on the lookup thread and must not block.
pub(crate) fn resolve_with(
    flow: Flow,
    done: impl FnOnce(Option<RunningProcessInfo>) + Send + 'static,
) {
    enqueue(Query::Owner(flow), done);
}

/// Await the owner of one flow without blocking an async worker.
pub(crate) async fn resolve(flow: Flow) -> Option<RunningProcessInfo> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    resolve_with(flow, move |owner| {
        let _ = tx.send(owner);
    });
    rx.await.ok().flatten()
}

/// Await the owning process of an accepted loopback client (`ESTAB`-only on Windows).
pub(crate) async fn resolve_peer(
    peer: SocketAddr,
    listener: SocketAddr,
) -> Option<RunningProcessInfo> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    enqueue(Query::Peer(peer, listener), move |owner| {
        let _ = tx.send(owner);
    });
    rx.await.ok().flatten()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{TcpListener, TcpStream, UdpSocket};

    #[test]
    fn batch_matches_single_lookups_for_live_sockets() {
        if !cfg!(any(windows, target_os = "linux", target_os = "macos")) {
            return;
        }
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let client = TcpStream::connect(server.local_addr().unwrap()).unwrap();
        let udp = UdpSocket::bind("127.0.0.1:0").unwrap();
        let tcp_flow = (
            TransportProtocol::Tcp,
            client.local_addr().unwrap(),
            client.peer_addr().unwrap(),
        );
        let udp_flow = (
            TransportProtocol::Udp,
            udp.local_addr().unwrap(),
            "127.0.0.1:9".parse().unwrap(),
        );
        let quic_flow = (
            TransportProtocol::Quic,
            udp.local_addr().unwrap(),
            "127.0.0.1:443".parse().unwrap(),
        );
        let bogus = (
            TransportProtocol::Tcp,
            "127.0.0.1:0".parse().unwrap(),
            "127.0.0.1:1".parse().unwrap(),
        );
        let got = lookup_batch(&[tcp_flow, udp_flow, quic_flow, bogus]);
        let me = std::process::id();
        assert_eq!(got[0].as_ref().map(|p| p.pid), Some(me));
        assert_eq!(got[1].as_ref().map(|p| p.pid), Some(me));
        assert_eq!(got[2].as_ref().map(|p| p.pid), Some(me));
        assert!(got[3].is_none());
    }

    #[tokio::test]
    async fn async_resolve_answers_through_the_lookup_thread() {
        if !cfg!(any(windows, target_os = "linux", target_os = "macos")) {
            return;
        }
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let client = TcpStream::connect(server.local_addr().unwrap()).unwrap();
        let flow = (
            TransportProtocol::Tcp,
            client.local_addr().unwrap(),
            client.peer_addr().unwrap(),
        );
        // Queued together, so they are answered by one or two scans.
        let tasks: Vec<_> = (0..20).map(|_| tokio::spawn(resolve(flow))).collect();
        for task in tasks {
            let owner = task.await.unwrap();
            assert_eq!(owner.map(|p| p.pid), Some(std::process::id()));
        }
    }
}
