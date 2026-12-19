//! Accept loop shared by the redirect engines that hand us TCP connections on
//! a loopback listener.

use super::{reset, runner, Intercepted, Relay, Slots, MAX_TCP_FLOWS};
use crate::EngineContext;
use arc_swap::ArcSwap;
use std::sync::Arc;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;

/// Accept until shutdown. `identify` returns the original flow for one
/// accepted connection, or `None` for a connection the OS did not redirect
/// (for example a stray local connect to our port), which is closed at once.
pub(crate) async fn tcp_accept_loop<F>(
    listener: TcpListener,
    ctx: Arc<ArcSwap<EngineContext>>,
    relay: Relay,
    mut stop: watch::Receiver<bool>,
    identify: F,
) where
    F: Fn(&TcpStream, std::net::SocketAddr) -> Option<Intercepted> + Send + 'static,
{
    let slots = Slots::new();
    loop {
        let accepted = tokio::select! {
            _ = runner::stopped(&mut stop) => return,
            accepted = listener.accept() => accepted,
        };
        let Ok((sock, peer)) = accepted else {
            // EMFILE and similar: back off briefly instead of spinning.
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            continue;
        };
        let Some(flow) = identify(&sock, peer) else {
            reset(&sock);
            continue;
        };
        let Some(slot) = slots.try_take(MAX_TCP_FLOWS) else {
            reset(&sock);
            continue;
        };
        let ctx = ctx.load_full();
        tokio::spawn(async move {
            let _slot = slot;
            relay.tcp(ctx, sock, flow).await;
        });
    }
}

/// Variant of [`tcp_accept_loop`] that runs blocking flow identification
/// (such as macOS `libproc` scans) off the accept loop and Tokio worker threads.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) async fn tcp_accept_loop_blocking<F>(
    listener: TcpListener,
    ctx: Arc<ArcSwap<EngineContext>>,
    relay: Relay,
    mut stop: watch::Receiver<bool>,
    identify: F,
) where
    F: Fn(Option<std::net::SocketAddr>, std::net::SocketAddr) -> Option<Intercepted>
        + Send
        + Sync
        + 'static,
{
    let slots = Slots::new();
    let identify = Arc::new(identify);
    loop {
        let accepted = tokio::select! {
            _ = runner::stopped(&mut stop) => return,
            accepted = listener.accept() => accepted,
        };
        let Ok((sock, peer)) = accepted else {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            continue;
        };
        let Some(slot) = slots.try_take(MAX_TCP_FLOWS) else {
            reset(&sock);
            continue;
        };
        let local = sock.local_addr().ok();
        let ctx = ctx.load_full();
        let identify = Arc::clone(&identify);
        tokio::spawn(async move {
            let _slot = slot;
            let flow = tokio::task::spawn_blocking(move || identify(local, peer))
                .await
                .ok()
                .flatten();
            let Some(flow) = flow else {
                reset(&sock);
                return;
            };
            relay.tcp(ctx, sock, flow).await;
        });
    }
}
