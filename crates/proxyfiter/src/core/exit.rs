use super::UnifiedCore;
use anyhow::Result;
use std::time::Duration;

impl UnifiedCore {
    /// Wait on the same runtime as the sampler. Do not hold application locks while waiting.
    pub fn wait_for_exit(&self, run_for: Option<Duration>) -> Result<()> {
        self.runtime().block_on(async {
            let monitor = async {
                while self.engine_status() == proxyfiter_engine::EngineStatus::Running {
                    tokio::time::sleep(Duration::from_secs(1)).await;
                }
                self.diagnostic().unwrap_or_else(|| "监听已停止".to_owned())
            };
            tokio::select! {
                result = tokio::signal::ctrl_c() => result?,
                result = terminate() => result?,
                () = deadline(run_for) => (),
                error = monitor => anyhow::bail!(error),
            }
            Ok(())
        })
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
    signal(SignalKind::terminate())?.recv().await;
    Ok(())
}

#[cfg(not(unix))]
async fn terminate() -> std::io::Result<()> {
    std::future::pending().await
}
