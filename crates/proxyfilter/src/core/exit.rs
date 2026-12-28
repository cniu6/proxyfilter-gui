use super::{notices, UnifiedCore};
use anyhow::{anyhow, Result};
use std::time::Duration;

impl UnifiedCore {
    fn headless_healthy(&self) -> bool {
        if self.lifecycle.ports.degraded() {
            return false;
        }
        let Some(guard) = self.lifecycle.session.try_lock() else {
            // A lifecycle transition is running; re-evaluate on the next tick.
            return true;
        };
        let want_running = guard.as_ref().is_some_and(|s| s.want_running);
        drop(guard);
        let status = self.engine_status();
        if want_running {
            status == proxyfilter_engine::EngineStatus::Running
        } else {
            // An explicit StopListener over IPC must not kill the headless daemon.
            status != proxyfilter_engine::EngineStatus::Degraded
        }
    }

    /// Wait until something asks the program to close. A failed listener does
    /// not end it: the window is there to put it right.
    #[cfg(feature = "web-shell")]
    pub(crate) fn wait_for_quit(&self) {
        self.runtime().block_on(self.exit.notified());
    }

    /// Wait on the same runtime as the sampler. Do not hold application locks while waiting.
    pub fn wait_for_exit(&self, run_for: Option<Duration>) -> Result<()> {
        self.runtime()
            .block_on(async {
                let monitor = async {
                    while self.headless_healthy() {
                        tokio::time::sleep(Duration::from_secs(1)).await;
                    }
                    if self.lifecycle.ports.degraded() {
                        return Err(anyhow!(crate::problem::Problem::new(
                            crate::i18n::problem::port_startup,
                            "PF3089"
                        )));
                    }
                    // The listener failure is already recorded and localized.
                    let problem = (*self.lifecycle.engine_error.read())
                        .or_else(|| self.engine_fault())
                        .unwrap_or(notices::LISTENER_STOPPED);
                    Err::<(), anyhow::Error>(anyhow::Error::new(problem))
                };
                tokio::select! {
                    result = tokio::signal::ctrl_c() => {
                        result.map_err(|_| anyhow!(notices::SIGNAL))?;
                    }
                    result = terminate() => {
                        result.map_err(|_| anyhow!(notices::SIGNAL))?;
                    }
                    () = deadline(run_for) => (),
                    () = self.exit.notified() => (),
                    result = monitor => result?,
                }
                Ok(())
            })
            .inspect_err(|error| notices::record(self.journal(), error))
    }
}

async fn deadline(run_for: Option<Duration>) {
    match run_for {
        Some(duration) => tokio::time::sleep(duration).await,
        None => std::future::pending().await,
    }
}

#[cfg(unix)]
async fn terminate() -> std::io::Result<()> {
    use tokio::signal::unix::{signal, SignalKind};
    let mut term = signal(SignalKind::terminate())?;
    // SIGHUP (the terminal went away) is an extra way to stop cleanly. If it
    // cannot be watched, keep running on SIGTERM alone rather than exiting.
    let hup = async {
        match signal(SignalKind::hangup()) {
            Ok(mut hup) => {
                hup.recv().await;
            }
            Err(_) => std::future::pending::<()>().await,
        }
    };
    tokio::select! {
        _ = term.recv() => Ok(()),
        () = hup => Ok(()),
    }
}

#[cfg(windows)]
async fn terminate() -> std::io::Result<()> {
    // Closing the console window is an extra way to stop cleanly. A process
    // without a console must not treat a failed registration as a stop.
    match tokio::signal::windows::ctrl_close() {
        Ok(mut close) => {
            close.recv().await;
        }
        Err(_) => std::future::pending::<()>().await,
    }
    Ok(())
}

#[cfg(not(any(unix, windows)))]
async fn terminate() -> std::io::Result<()> {
    std::future::pending().await
}

impl UnifiedCore {
    /// Stop engines and restore system settings when the desktop app is told
    /// to end by a signal (logout, `kill`, a service manager, a closed
    /// terminal). Without this the process dies before any undo list runs and
    /// leaves the host's traffic redirected to ports nobody listens on.
    #[cfg(all(unix, feature = "console"))]
    pub fn stop_on_signal(self: &std::sync::Arc<Self>) {
        use tokio::signal::unix::{signal, SignalKind};
        let weak = std::sync::Arc::downgrade(self);
        self.runtime().spawn(async move {
            let (Ok(mut term), Ok(mut int), Ok(mut hup)) = (
                signal(SignalKind::terminate()),
                signal(SignalKind::interrupt()),
                signal(SignalKind::hangup()),
            ) else {
                return;
            };
            tokio::select! {
                _ = term.recv() => (),
                _ = int.recv() => (),
                _ = hup.recv() => (),
            }
            let Some(core) = weak.upgrade() else {
                return;
            };
            // `shutdown` drives the runtime itself, so leave the worker first.
            std::thread::spawn(move || {
                let already_stopped = core
                    .lifecycle
                    .session
                    .try_lock()
                    .is_some_and(|session| session.as_ref().is_none_or(|s| s.closing));
                if already_stopped {
                    return;
                }
                let code = i32::from(core.shutdown().is_err());
                std::process::exit(code);
            });
        });
    }
}
