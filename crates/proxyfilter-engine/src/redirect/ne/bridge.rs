//! Our end of the system extension's loopback bridge: authenticate each
//! connection, then relay it through the same rule path as every other
//! redirect engine. Platform-independent, so it is tested on any OS.

use super::wire::{self, Endpoint, Header, KIND_TCP, KIND_UDP, TOKEN_LEN};
use crate::transparent::runner;
use crate::transparent::udp::{ReturnPath, ReturnSink, UdpHub};
use crate::transparent::{reset, Intercepted, Relay, Slots};
use crate::EngineContext;
use arc_swap::ArcSwap;
use std::io;
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::AsyncWriteExt;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, watch};

/// How long the extension may take to send a header.
const HEADER_TIMEOUT: Duration = Duration::from_secs(5);

/// Accept bridge connections until shutdown.
pub(crate) async fn serve(
    listener: TcpListener,
    token: [u8; TOKEN_LEN],
    ctx: Arc<ArcSwap<EngineContext>>,
    relay: Relay,
    mut stop: watch::Receiver<bool>,
) {
    let slots = Slots::new();
    loop {
        let accepted = tokio::select! {
            _ = runner::stopped(&mut stop) => return,
            accepted = listener.accept() => accepted,
        };
        let Ok((sock, peer)) = accepted else {
            tokio::time::sleep(Duration::from_millis(20)).await;
            continue;
        };
        // Only this host may talk to the bridge; the token proves it is ours.
        if !peer.ip().to_canonical().is_loopback() {
            continue;
        }
        let limit = crate::limits::flow_limit(&ctx.load());
        let Some(slot) = slots.try_take(limit) else {
            crate::limits::note_limit_reached(&ctx.load(), relay.mode.short_name(), limit);
            reset(&sock);
            continue;
        };
        let ctx = ctx.clone();
        tokio::spawn(async move {
            let _slot = slot;
            handle(sock, token, ctx, relay).await;
        });
    }
}

async fn handle(
    mut sock: TcpStream,
    token: [u8; TOKEN_LEN],
    ctx: Arc<ArcSwap<EngineContext>>,
    relay: Relay,
) {
    let header = match tokio::time::timeout(HEADER_TIMEOUT, Header::read(&mut sock)).await {
        Ok(Ok(h)) if wire::token_matches(&h.token, &token) => h,
        _ => {
            reset(&sock);
            return;
        }
    };
    let owner = (header.pid != 0)
        .then(|| crate::process::process_by_pid(header.pid, &header.path))
        .flatten();
    let src = match header.src {
        Endpoint::Addr(a) => a,
        _ => SocketAddr::from((Ipv4Addr::UNSPECIFIED, 0)),
    };
    match header.kind {
        KIND_TCP => {
            let Some(dst) = resolve(&header.dst).await else {
                reset(&sock);
                return;
            };
            let flow = Intercepted {
                src,
                dst,
                owner,
                local: None,
            };
            relay.tcp(ctx.load_full(), sock, flow).await;
        }
        KIND_UDP => udp(sock, ctx, relay, src, owner).await,
        _ => reset(&sock),
    }
}

/// A numeric endpoint as is; a host name through the system resolver.
async fn resolve(ep: &Endpoint) -> Option<SocketAddr> {
    match ep {
        Endpoint::Addr(a) => Some(*a),
        Endpoint::Host(host, port) => tokio::time::timeout(
            HEADER_TIMEOUT,
            tokio::net::lookup_host((host.as_str(), *port)),
        )
        .await
        .ok()?
        .ok()?
        .find(wire::valid_address),
        Endpoint::None => None,
    }
}

/// One app UDP flow: datagrams in frames, each with its own destination.
async fn udp(
    sock: TcpStream,
    ctx: Arc<ArcSwap<EngineContext>>,
    relay: Relay,
    src: SocketAddr,
    owner: Option<crate::process::RunningProcessInfo>,
) {
    let (mut rd, mut wr) = sock.into_split();
    let (tx, mut rx) = mpsc::channel::<Vec<u8>>(256);
    let writer = tokio::spawn(async move {
        while let Some(frame) = rx.recv().await {
            if wr.write_all(&frame).await.is_err() {
                return;
            }
        }
    });
    let mut hub = UdpHub::new(relay, Arc::new(Framed(tx)));
    let rt = tokio::runtime::Handle::current();
    while let Ok((dst, payload)) = wire::read_frame(&mut rd).await {
        let Some(dst) = resolve(&dst).await else {
            continue;
        };
        let flow = Intercepted {
            src,
            dst,
            owner: owner.clone(),
            local: None,
        };
        hub.dispatch(&ctx.load_full(), flow, payload, &rt);
    }
    // The extension closed the flow: end every session and the writer.
    drop(hub);
    writer.abort();
}

/// Replies go back over the bridge, stamped with the address they came from.
struct Framed(mpsc::Sender<Vec<u8>>);

struct FramedSink {
    tx: mpsc::Sender<Vec<u8>>,
    from: Endpoint,
}

impl ReturnPath for Framed {
    fn open(&self, flow: &Intercepted) -> io::Result<Box<dyn ReturnSink>> {
        Ok(Box::new(FramedSink {
            tx: self.0.clone(),
            from: Endpoint::Addr(flow.dst),
        }))
    }
}

impl ReturnSink for FramedSink {
    fn send(&mut self, payload: &[u8]) -> io::Result<()> {
        match self.tx.try_send(wire::frame(&self.from, payload)?) {
            Ok(()) => Ok(()),
            Err(mpsc::error::TrySendError::Full(_)) => Err(io::ErrorKind::WouldBlock.into()),
            Err(mpsc::error::TrySendError::Closed(_)) => Err(io::ErrorKind::BrokenPipe.into()),
        }
    }
}
