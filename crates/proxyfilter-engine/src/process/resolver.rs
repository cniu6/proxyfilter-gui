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

type Done = Box<dyn FnOnce(Option<RunningProcessInfo>) + Send>;

/// Most requests answered by one scan; the rest wait for the next one.
const MAX_BATCH: usize = 512;

fn queue() -> &'static mpsc::Sender<(Flow, Done)> {
    static QUEUE: OnceLock<mpsc::Sender<(Flow, Done)>> = OnceLock::new();
    QUEUE.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<(Flow, Done)>();
        std::thread::Builder::new()
            .name("pf-owner-lookup".into())
            .spawn(move || serve(rx))
            .expect("spawn owner lookup thread");
        tx
    })
}

fn serve(rx: mpsc::Receiver<(Flow, Done)>) {
    while let Ok(first) = rx.recv() {
        let mut jobs = vec![first];
        while jobs.len() < MAX_BATCH {
            match rx.try_recv() {
                Ok(job) => jobs.push(job),
                Err(_) => break,
            }
        }
        let flows: Vec<Flow> = jobs.iter().map(|(flow, _)| *flow).collect();
        for ((_, done), owner) in jobs.into_iter().zip(lookup_batch(&flows)) {
            done(owner);
        }
    }
}

/// Same answers as calling `lookup_tcp_owner` / `lookup_udp_owner` per flow.
pub(crate) fn lookup_batch(flows: &[Flow]) -> Vec<Option<RunningProcessInfo>> {
    #[cfg(target_os = "linux")]
    {
        let valid: Vec<bool> = flows.iter().map(|f| plausible(*f)).collect();
        let kept: Vec<Flow> = flows
            .iter()
            .zip(&valid)
            .filter(|(_, ok)| **ok)
            .map(|(f, _)| *f)
            .collect();
        let mut found =
            super::linux_procfs::owners_batch(std::path::Path::new("/proc"), &kept).into_iter();
        valid
            .into_iter()
            .map(|ok| if ok { found.next().flatten() } else { None })
            .collect()
    }
    #[cfg(not(target_os = "linux"))]
    {
        flows.iter().map(|f| lookup_one(*f)).collect()
    }
}

#[cfg(target_os = "linux")]
fn plausible((proto, local, remote): Flow) -> bool {
    let tcp_ok = !remote.ip().is_unspecified()
        && remote.port() != 0
        && !local.ip().is_unspecified()
        && local.ip().to_canonical().is_ipv4() == remote.ip().to_canonical().is_ipv4();
    local.port() != 0 && (proto == TransportProtocol::Udp || tcp_ok)
}

#[cfg_attr(target_os = "linux", allow(dead_code))]
fn lookup_one((proto, local, remote): Flow) -> Option<RunningProcessInfo> {
    match proto {
        TransportProtocol::Udp | TransportProtocol::Quic => super::lookup_udp_owner(local, remote),
        _ => super::lookup_tcp_owner(local, remote),
    }
}

/// Queue a lookup; `done` runs on the lookup thread and must not block.
pub(crate) fn resolve_with(
    flow: Flow,
    done: impl FnOnce(Option<RunningProcessInfo>) + Send + 'static,
) {
    if let Err(mpsc::SendError((flow, done))) = queue().send((flow, Box::new(done))) {
        // The thread is gone (it never exits normally); answer in place.
        done(lookup_one(flow));
    }
}

/// Await the owner of one flow without blocking an async worker.
pub(crate) async fn resolve(flow: Flow) -> Option<RunningProcessInfo> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    resolve_with(flow, move |owner| {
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
        let bogus = (
            TransportProtocol::Tcp,
            "127.0.0.1:0".parse().unwrap(),
            "127.0.0.1:1".parse().unwrap(),
        );
        let got = lookup_batch(&[tcp_flow, udp_flow, bogus]);
        let me = std::process::id();
        assert_eq!(got[0].as_ref().map(|p| p.pid), Some(me));
        assert_eq!(got[1].as_ref().map(|p| p.pid), Some(me));
        assert!(got[2].is_none());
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
