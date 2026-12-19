//! Windows WFP connect redirect: our kernel callout driver
//! (`windows/wfp-redirect`) points every app's outbound TCP connect at our
//! loopback listener and attaches the original destination and the app's PID,
//! which we read back from the accepted socket. Nothing is injected into the
//! apps and no route, adapter or proxy setting changes. Redirection stops as
//! soon as our device handle closes, so a crash leaves no app pointed at a
//! dead port.

pub(crate) mod abi;
#[cfg(windows)]
mod driver;

#[cfg(windows)]
pub(crate) use running::start;

#[cfg(windows)]
mod running {
    use super::{abi, driver};
    use crate::redirect::Active;
    use crate::transparent::runner::{self, Runner};
    use crate::transparent::serve::tcp_accept_loop;
    use crate::transparent::{Intercepted, Relay};
    use crate::tun::device::OutboundGuard;
    use crate::EngineContext;
    use anyhow::{Context, Result};
    use arc_swap::ArcSwap;
    use proxyfilter_core::EngineMode;
    use std::net::TcpListener;
    use std::os::windows::io::AsRawSocket;
    use std::sync::Arc;
    use tokio::sync::watch;

    /// The driver never redirects our own process, so upstream connections
    /// need no marking.
    const RELAY: Relay = Relay {
        mode: EngineMode::WfpCalloutRedirect,
        unknown_name: "wfp-redirect-client",
        guard: OutboundGuard::None,
    };

    struct Running {
        runner: Runner,
        device: driver::Device,
    }

    pub(crate) fn start(ctx: Arc<EngineContext>) -> Result<Box<dyn Active>> {
        let tcp4 = TcpListener::bind("127.0.0.1:0").context("无法监听 127.0.0.1")?;
        let tcp6 = TcpListener::bind("[::1]:0").ok();
        let port4 = tcp4.local_addr()?.port();
        let port6 = match &tcp6 {
            Some(l) => l.local_addr()?.port(),
            None => {
                ctx.telemetry.mem_logs().push(
                    proxyfilter_core::MemLogLevel::Warn,
                    proxyfilter_core::MemLogCategory::Engine,
                    "wfp-redirect",
                    "Failed to bind [::1]:0; IPv6 and dual-stack IPv4-mapped TCP redirect disabled",
                );
                0
            }
        };
        for sock in [Some(&tcp4), tcp6.as_ref()].into_iter().flatten() {
            sock.set_nonblocking(true)?;
        }
        driver::ensure_service().context("无法加载 WFP 重定向驱动")?;
        let device = driver::Device::open().context("无法打开 WFP 重定向驱动")?;
        let runner = Runner::spawn("wfp-redirect", ctx, move |ctx, stop, ready| async move {
            let result = serve([Some(tcp4), tcp6], ctx, stop.clone());
            let ok = result.is_ok();
            let _ = ready.send(result);
            if ok {
                let mut stop = stop;
                runner::stopped(&mut stop).await;
            }
        })?;
        if let Err(err) = device.start(port4, port6) {
            let _ = runner.stop();
            return Err(err.context("WFP 重定向驱动拒绝启动"));
        }
        Ok(Box::new(Running { runner, device }))
    }

    fn serve(
        listeners: [Option<TcpListener>; 2],
        ctx: Arc<ArcSwap<EngineContext>>,
        stop: watch::Receiver<bool>,
    ) -> Result<()> {
        for listener in listeners.into_iter().flatten() {
            let listener = tokio::net::TcpListener::from_std(listener)?;
            tokio::spawn(tcp_accept_loop(
                listener,
                Arc::clone(&ctx),
                RELAY,
                stop.clone(),
                |sock, peer| {
                    let raw = driver::redirect_context(sock.as_raw_socket())?;
                    let context = abi::Context::parse(&raw)?;
                    Some(Intercepted {
                        src: peer,
                        dst: context.dst,
                        domain: None,
                        owner: crate::process::process_by_pid(context.pid, ""),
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
            // Stop redirecting before the listeners close.
            self.device.stop();
            drop(self.device);
            self.runner.stop()
        }
    }
}
