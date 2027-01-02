//! macOS pf per-app redirect for TCP: no TUN device, no system proxy, and
//! nothing loaded into the apps. See [`rules`] for what is installed.

pub(crate) mod natlook;
pub(crate) mod rules;

#[cfg(target_os = "macos")]
pub(crate) use running::start;

#[cfg(target_os = "macos")]
mod running {
    use super::{natlook, rules};
    use crate::redirect::Active;
    use crate::transparent::runner::{self, Runner};
    use crate::transparent::serve::tcp_accept_loop_blocking;
    use crate::transparent::{Intercepted, Relay};
    use crate::tun::device::OutboundGuard;
    use crate::EngineContext;
    use anyhow::{Context, Result};
    use arc_swap::ArcSwap;
    use proxyfilter_core::EngineMode;
    use std::fs::File;
    use std::net::TcpListener;
    use std::os::fd::AsRawFd;
    use std::sync::Arc;
    use tokio::sync::watch;

    /// Root-owned sockets, ours included, are never redirected (`user != 0`),
    /// so upstream connections need no extra marking.
    const RELAY: Relay = Relay {
        mode: EngineMode::PfRedirect,
        unknown_name: "pf-client",
        guard: OutboundGuard::None,
    };

    struct Running {
        runner: Runner,
        token: String,
        guard: Option<crate::kill_guard::Guard>,
    }

    pub(crate) fn start(ctx: Arc<EngineContext>) -> Result<Box<dyn Active>> {
        let dev = File::options()
            .read(true)
            .write(true)
            .open("/dev/pf")
            .context("无法打开 /dev/pf（需要以 root 运行）")?;
        let _ = rules::reclaim(crate::leftovers::port_in_use);
        let tcp4 = TcpListener::bind("127.0.0.1:0").context("无法监听 127.0.0.1")?;
        let tcp6 = TcpListener::bind("[::1]:0").ok();
        let ports = rules::Ports {
            tcp4: tcp4.local_addr()?.port(),
            tcp6: tcp6
                .as_ref()
                .map(|s| s.local_addr().map(|a| a.port()))
                .transpose()?,
        };
        for sock in [Some(&tcp4), tcp6.as_ref()].into_iter().flatten() {
            sock.set_nonblocking(true)?;
        }
        let dev = Arc::new(dev);
        let runner = Runner::spawn("pf-redirect", ctx, move |ctx, stop, ready| async move {
            let result = serve([Some(tcp4), tcp6], dev, ctx, stop.clone());
            let ok = result.is_ok();
            let _ = ready.send(result);
            if ok {
                let mut stop = stop;
                runner::stopped(&mut stop).await;
            }
        })?;
        match rules::install(ports) {
            Ok(token) => {
                let pfctl = std::path::Path::new(rules::PFCTL);
                let mut undo = vec![(
                    pfctl,
                    vec![
                        "-a".to_owned(),
                        rules::ANCHOR.to_owned(),
                        "-F".to_owned(),
                        "all".to_owned(),
                    ],
                )];
                if !token.is_empty() {
                    undo.push((pfctl, vec!["-X".to_owned(), token.clone()]));
                }
                let guard = crate::kill_guard::Guard::arm(&undo);
                if guard.is_none() {
                    tracing::warn!("could not start the pf cleanup watcher; a killed process leaves its anchor until the next start");
                }
                Ok(Box::new(Running {
                    runner,
                    token,
                    guard,
                }))
            }
            Err(err) => {
                let _ = runner.stop();
                Err(err.context("安装 pf 重定向规则失败"))
            }
        }
    }

    fn serve(
        listeners: [Option<TcpListener>; 2],
        dev: Arc<File>,
        ctx: Arc<ArcSwap<EngineContext>>,
        stop: watch::Receiver<bool>,
    ) -> Result<()> {
        for listener in listeners.into_iter().flatten() {
            let listener = tokio::net::TcpListener::from_std(listener)?;
            let dev = Arc::clone(&dev);
            tokio::spawn(tcp_accept_loop_blocking(
                listener,
                Arc::clone(&ctx),
                RELAY,
                stop.clone(),
                move |local, peer| {
                    let local = local?;
                    let dst = natlook::lookup(dev.as_raw_fd(), peer, local).ok()?;
                    let owner = crate::process::lookup_tcp_owner(peer, dst)
                        .or_else(|| crate::process::lookup_tcp_owner(peer, local));
                    if owner.as_ref().is_some_and(|p| p.pid == std::process::id()) {
                        return None;
                    }
                    Some(Intercepted {
                        src: peer,
                        dst,
                        domain: None,
                        owner,
                        local: None,
                    })
                },
            ));
        }
        Ok(())
    }

    impl Active for Running {
        fn replace(&self, ctx: Arc<EngineContext>) {
            self.runner.ctx.store(ctx);
        }

        fn healthy(&self) -> bool {
            !self.runner.is_finished()
        }

        fn stop(self: Box<Self>) -> Result<()> {
            let Self {
                runner,
                token,
                guard,
            } = *self;
            rules::remove(Some(&token));
            if let Some(guard) = guard {
                guard.disarm();
            }
            runner.stop()
        }
    }
}
