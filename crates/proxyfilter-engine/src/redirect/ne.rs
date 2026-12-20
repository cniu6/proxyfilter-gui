//! macOS Network Extension per-app proxy. A signed system extension
//! (`macos/NetworkExtension`) receives every app flow from the OS together
//! with the app's identity and forwards it to our loopback bridge; we apply
//! the rules exactly as for the other redirect engines. Nothing is injected
//! into the apps, and no firewall, route or proxy setting is changed.

pub(crate) mod bridge;
#[cfg(target_os = "macos")]
mod control;
mod monitor;
#[cfg(test)]
mod tests;
pub(crate) mod wire;

use crate::transparent::Relay;
use crate::tun::device::OutboundGuard;
use proxyfilter_core::EngineMode;

/// The extension skips flows from our own process, so upstream connections
/// need no marking.
pub(crate) const RELAY: Relay = Relay {
    mode: EngineMode::NetworkExtension,
    unknown_name: "ne-client",
    guard: OutboundGuard::None,
};

/// A fresh bridge token from the kernel's random source.
pub(crate) fn new_token() -> std::io::Result<[u8; wire::TOKEN_LEN]> {
    use std::io::Read;
    let mut token = [0u8; wire::TOKEN_LEN];
    std::fs::File::open("/dev/urandom")?.read_exact(&mut token)?;
    Ok(token)
}

#[cfg(target_os = "macos")]
pub(crate) use running::start;

/// Switch off a proxy that a killed run left on. At start nothing of ours
/// runs yet, so a connected proxy points at a bridge that no longer exists.
#[cfg(target_os = "macos")]
pub(crate) fn stop_leftover() -> bool {
    control::connected() && control::stop().is_ok()
}

#[cfg(target_os = "macos")]
mod running {
    use super::{bridge, control, monitor, new_token, RELAY};
    use crate::redirect::Active;
    use crate::transparent::runner::Runner;
    use crate::EngineContext;
    use anyhow::{Context, Result};
    use std::net::TcpListener;
    use std::sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    };
    use std::time::Duration;

    struct Running {
        runner: Runner,
        live: Arc<AtomicBool>,
    }

    pub(crate) fn start(ctx: Arc<EngineContext>) -> Result<Box<dyn Active>> {
        let listener = TcpListener::bind("127.0.0.1:0").context("无法监听 127.0.0.1")?;
        listener.set_nonblocking(true)?;
        let port = listener.local_addr()?.port();
        let token = new_token().context("无法生成桥接口令")?;
        let live = Arc::new(AtomicBool::new(false));
        let observed = live.clone();
        let runner = Runner::spawn("ne-bridge", ctx, move |ctx, stop, ready| async move {
            let listener = match tokio::net::TcpListener::from_std(listener) {
                Ok(l) => l,
                Err(err) => {
                    let _ = ready.send(Err(err.into()));
                    return;
                }
            };
            let _ = ready.send(Ok(()));
            tokio::select! {
                _ = bridge::serve(listener, token, ctx, RELAY, stop.clone()) => {},
                _ = monitor::monitor(stop, observed, Duration::from_secs(5), control::connected) => {},
            }
        })?;
        if let Err(err) = control::start(port, &token, std::process::id()) {
            let _ = runner.stop();
            return Err(err);
        }
        live.store(true, Ordering::Release);
        Ok(Box::new(Running { runner, live }))
    }

    impl Active for Running {
        fn replace(&self, ctx: Arc<EngineContext>) {
            self.runner.ctx.store(ctx);
        }

        fn healthy(&self) -> bool {
            !self.runner.is_finished() && self.live.load(Ordering::Acquire)
        }

        fn stop(self: Box<Self>) -> Result<()> {
            self.live.store(false, Ordering::Release);
            let stopped = control::stop();
            let closed = self.runner.stop();
            stopped.and(closed)
        }
    }
}
