//! The running engine: relay listeners, the DLL's pipe and the process watcher.

use super::injector::Injector;
use super::table::{Ports, Table};
use super::{pipe, watcher};
use crate::redirect::Active;
use crate::transparent::runner::{self, Runner};
use crate::transparent::serve::tcp_accept_loop;
use crate::transparent::{Intercepted, Relay};
use crate::tun::device::OutboundGuard;
use crate::EngineContext;
use anyhow::{Context, Result};
use proxyfilter_core::EngineMode;
use std::net::{SocketAddr, TcpListener};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;

/// Our own process is never hooked, so upstream connections need no marking.
const RELAY: Relay = Relay {
    mode: EngineMode::ProcessHook,
    unknown_name: "hooked-client",
    guard: OutboundGuard::None,
};

struct Running {
    runner: Runner,
    stop: Arc<AtomicBool>,
    watcher: JoinHandle<()>,
    loop_guard: Arc<crate::LoopGuard>,
    listeners: Vec<SocketAddr>,
}

pub(crate) fn start(ctx: Arc<EngineContext>) -> Result<Box<dyn Active>> {
    let injector = Injector::open().context("进程注入组件不可用")?;
    let tcp4 = TcpListener::bind("127.0.0.1:0").context("无法监听 127.0.0.1")?;
    let tcp6 = TcpListener::bind("[::1]:0").ok();
    let mut listeners = vec![tcp4.local_addr()?];
    if let Some(tcp6) = &tcp6 {
        listeners.push(tcp6.local_addr()?);
    }
    let ports = Ports {
        v4: listeners[0].port(),
        v6: listeners.get(1).map_or(0, SocketAddr::port),
    };
    for sock in [Some(&tcp4), tcp6.as_ref()].into_iter().flatten() {
        sock.set_nonblocking(true)?;
    }
    let loop_guard = Arc::clone(&ctx.loop_guard);
    let table = Arc::new(Table::default());
    let runner = Runner::spawn(
        "process-hook",
        ctx,
        move |ctx, mut stop, ready| async move {
            let setup = (|| -> Result<_> {
                let server = pipe::bind()?;
                let tcp4 = tokio::net::TcpListener::from_std(tcp4)?;
                let tcp6 = tcp6.map(tokio::net::TcpListener::from_std).transpose()?;
                Ok((server, tcp4, tcp6))
            })();
            let (server, tcp4, tcp6) = match setup {
                Ok(parts) => parts,
                Err(err) => {
                    let _ = ready.send(Err(err));
                    return;
                }
            };
            for listener in [Some(tcp4), tcp6].into_iter().flatten() {
                let table = Arc::clone(&table);
                tokio::spawn(tcp_accept_loop(
                    listener,
                    Arc::clone(&ctx),
                    RELAY,
                    stop.clone(),
                    move |_, peer| {
                        let (pid, dst) = table.take(peer)?;
                        Some(Intercepted {
                            src: peer,
                            dst,
                            domain: None,
                            owner: crate::process::process_by_pid(pid, ""),
                            local: None,
                        })
                    },
                ));
            }
            tokio::spawn(pipe::serve(server, table, ports));
            let _ = ready.send(Ok(()));
            runner::stopped(&mut stop).await;
        },
    )?;
    for listener in &listeners {
        loop_guard.register_listener(*listener);
    }
    let stop = Arc::new(AtomicBool::new(false));
    let watch_ctx = Arc::clone(&runner.ctx);
    let watch_stop = Arc::clone(&stop);
    let watcher = std::thread::Builder::new()
        .name("process-hook-watch".into())
        .spawn(move || watcher::run(injector, watch_ctx, watch_stop))?;
    Ok(Box::new(Running {
        runner,
        stop,
        watcher,
        loop_guard,
        listeners,
    }))
}

impl Active for Running {
    fn replace(&self, ctx: Arc<EngineContext>) {
        self.runner.ctx.store(ctx);
    }

    fn healthy(&self) -> bool {
        !self.runner.is_finished() && !self.watcher.is_finished()
    }

    /// The DLL stays in the programs that have it, and finds no engine: they
    /// connect directly again.
    fn stop(self: Box<Self>) -> Result<()> {
        self.stop.store(true, Ordering::Release);
        let _ = self.watcher.join();
        for listener in &self.listeners {
            self.loop_guard.unregister_listener(*listener);
        }
        self.runner.stop()
    }
}
