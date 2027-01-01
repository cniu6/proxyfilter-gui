//! A dedicated runtime thread for one redirect engine's accept and receive loops.

use crate::EngineContext;
use anyhow::{bail, Context, Result};
use arc_swap::ArcSwap;
use std::future::Future;
use std::sync::{mpsc, Arc};
use std::thread::{self, JoinHandle};
use std::time::Duration;
use tokio::sync::watch;

/// Owns the loops of a running redirect engine. Dropping without `stop`
/// still signals shutdown, but only `stop` waits for the loops to finish.
pub(crate) struct Runner {
    pub ctx: Arc<ArcSwap<EngineContext>>,
    shutdown: watch::Sender<bool>,
    thread: Option<JoinHandle<()>>,
}

impl Runner {
    /// Start `body` on a fresh multi-thread runtime. `body` gets the shared
    /// context, a shutdown signal and the runtime handle, and must return once
    /// the signal flips. Setup errors inside `body` are reported here.
    pub(crate) fn spawn<F, Fut>(name: &str, ctx: Arc<EngineContext>, body: F) -> Result<Self>
    where
        F: FnOnce(
                Arc<ArcSwap<EngineContext>>,
                watch::Receiver<bool>,
                mpsc::SyncSender<Result<()>>,
            ) -> Fut
            + Send
            + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        let swap = Arc::new(ArcSwap::from(ctx));
        let worker_ctx = Arc::clone(&swap);
        let (shutdown, rx) = watch::channel(false);
        let (ready_tx, ready_rx) = mpsc::sync_channel::<Result<()>>(1);
        let thread_name = name.to_owned();
        let thread = thread::Builder::new().name(name.into()).spawn(move || {
            let runtime = match tokio::runtime::Builder::new_multi_thread()
                .worker_threads(crate::limits::relay_workers())
                .thread_name(thread_name)
                .enable_all()
                .build()
            {
                Ok(rt) => rt,
                Err(err) => {
                    let _ = ready_tx.send(Err(err.into()));
                    return;
                }
            };
            runtime.block_on(body(worker_ctx, rx, ready_tx));
            runtime.shutdown_timeout(Duration::from_secs(1));
        })?;
        let ready = ready_rx
            .recv_timeout(Duration::from_secs(10))
            .context("重定向引擎初始化超时")?;
        let mut runner = Self {
            ctx: swap,
            shutdown,
            thread: Some(thread),
        };
        if let Err(err) = ready {
            let _ = runner.stop_inner();
            return Err(err);
        }
        Ok(runner)
    }

    pub(crate) fn is_finished(&self) -> bool {
        self.thread.as_ref().is_none_or(|t| t.is_finished())
    }

    /// Signal shutdown and wait for the loops.
    pub(crate) fn stop(mut self) -> Result<()> {
        self.stop_inner()
    }

    fn stop_inner(&mut self) -> Result<()> {
        let _ = self.shutdown.send(true);
        if let Some(thread) = self.thread.take() {
            if thread.join().is_err() {
                bail!("重定向引擎工作线程异常退出");
            }
        }
        Ok(())
    }
}

impl Drop for Runner {
    fn drop(&mut self) {
        let _ = self.shutdown.send(true);
    }
}

/// Resolve when `rx` reports shutdown or its sender is gone.
pub(crate) async fn stopped(rx: &mut watch::Receiver<bool>) {
    while !*rx.borrow() {
        if rx.changed().await.is_err() {
            return;
        }
    }
}
