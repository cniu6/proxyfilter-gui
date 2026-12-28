//! The running engine on Linux: relay listeners and the Unix socket the
//! preloaded library reports to. Nothing about the system changes; only
//! programs started with `proxyfilter run` come here.

use super::protocol::{Reply, Request, REQUEST_LEN, SOCKET_NAME};
use super::table::{Ports, Table};
use crate::redirect::Active;
use crate::transparent::runner::{self, Runner};
use crate::transparent::serve::tcp_accept_loop;
use crate::transparent::{Intercepted, Relay};
use crate::tun::device::OutboundGuard;
use crate::EngineContext;
use anyhow::{Context, Result};
use proxyfilter_core::EngineMode;
use std::net::{SocketAddr, TcpListener};
use std::os::linux::net::SocketAddrExt;
use std::os::unix::net::{SocketAddr as UnixAddr, UnixListener};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// Our own process is never preloaded, so upstream connections need no marking.
const RELAY: Relay = Relay {
    mode: EngineMode::ProcessHook,
    unknown_name: "hooked-client",
    guard: OutboundGuard::None,
};
/// How long a client has to send its request or take its reply.
const PATIENCE: Duration = Duration::from_secs(2);
/// Clients served at once; more wait in the socket's backlog.
const AT_ONCE: usize = 256;

struct Running {
    runner: Runner,
    loop_guard: Arc<crate::LoopGuard>,
    listeners: Vec<SocketAddr>,
}

fn control() -> Result<UnixListener> {
    let name = UnixAddr::from_abstract_name(SOCKET_NAME)?;
    let listener = UnixListener::bind_addr(&name)
        .context("无法创建进程注入的控制套接字（是否已有另一个实例在运行？）")?;
    listener.set_nonblocking(true)?;
    Ok(listener)
}

pub(crate) fn start(ctx: Arc<EngineContext>) -> Result<Box<dyn Active>> {
    let control = control()?;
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
                Ok((
                    tokio::net::UnixListener::from_std(control)?,
                    tokio::net::TcpListener::from_std(tcp4)?,
                    tcp6.map(tokio::net::TcpListener::from_std).transpose()?,
                ))
            })();
            let (control, tcp4, tcp6) = match setup {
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
            let _ = ready.send(Ok(()));
            let slots = Arc::new(tokio::sync::Semaphore::new(AT_ONCE));
            loop {
                let accepted = tokio::select! {
                    _ = runner::stopped(&mut stop) => return,
                    accepted = async {
                        let slot = Arc::clone(&slots).acquire_owned().await;
                        control.accept().await.map(|(stream, _)| (stream, slot))
                    } => accepted,
                };
                let Ok((stream, slot)) = accepted else {
                    tokio::time::sleep(Duration::from_millis(20)).await;
                    continue;
                };
                let table = Arc::clone(&table);
                tokio::spawn(async move {
                    let _slot = slot;
                    answer(stream, &table, ports).await;
                });
            }
        },
    )?;
    for listener in &listeners {
        loop_guard.register_listener(*listener);
    }
    Ok(Box::new(Running {
        runner,
        loop_guard,
        listeners,
    }))
}

async fn answer(mut stream: tokio::net::UnixStream, table: &Table, ports: Ports) {
    // The kernel says who is calling. A program in another PID namespace (a
    // sandbox) knows itself by a different number than we do.
    let Some(pid) = stream
        .peer_cred()
        .ok()
        .and_then(|cred| cred.pid())
        .and_then(|pid| u32::try_from(pid).ok())
    else {
        return;
    };
    let mut bytes = [0u8; REQUEST_LEN];
    let read = tokio::time::timeout(PATIENCE, stream.read_exact(&mut bytes)).await;
    if !matches!(read, Ok(Ok(_))) {
        return;
    }
    let Some(request) = Request::decode(&bytes) else {
        return;
    };
    // No listener for this family: hang up, and the program's connect fails.
    let Some(port) = ports.for_dst(request.dst) else {
        return;
    };
    table.announce(Request { pid, ..request });
    let reply = Reply::Redirect(port).encode();
    let _ = tokio::time::timeout(PATIENCE, stream.write_all(&reply)).await;
}

impl Active for Running {
    fn replace(&self, ctx: Arc<EngineContext>) {
        self.runner.ctx.store(ctx);
    }

    fn healthy(&self) -> bool {
        !self.runner.is_finished()
    }

    /// Programs still running find no engine and connect directly again.
    fn stop(self: Box<Self>) -> Result<()> {
        for listener in &self.listeners {
            self.loop_guard.unregister_listener(*listener);
        }
        self.runner.stop()
    }
}
