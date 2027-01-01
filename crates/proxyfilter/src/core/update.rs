//! Desktop release checks are independent of the traffic engine and its routing policy.
pub(crate) use super::shared::{Asset, Check, Fault, Kind, Release, Transfer, UpdateRoute};
mod cache;
pub(crate) mod install;
mod release;
pub(crate) mod restart;
#[cfg(feature = "desktop")]
pub(crate) use restart::wait_for_exit;
use restart::Restart;
#[cfg(test)]
mod tests;
mod transport;

use super::UnifiedCore;
use std::sync::Arc;
use tokio::task::JoinHandle;

/// What stops a running download.
#[cfg(feature = "desktop")]
pub(crate) use tokio::task::AbortHandle as Cancel;

const REPO: &str = env!("CARGO_PKG_REPOSITORY");
const MAX_ASSET: u64 = 256 * 1024 * 1024;

#[derive(Clone, Copy)]
struct Target {
    os: &'static str,
    arch: &'static str,
    kind: Kind,
    /// Linux only: the installed copy came from the RPM, not the Debian package.
    rpm: bool,
    /// Linux only: this portable copy runs from an AppImage, so an update
    /// replaces that file, not the read-only binary mounted inside it.
    appimage: bool,
}

/// The private staging directory is removed when a download fails or is discarded.
pub(crate) struct Download {
    dir: tempfile::TempDir,
    asset: Asset,
}

impl Download {
    fn path(&self) -> std::path::PathBuf {
        self.dir.path().join(&self.asset.name)
    }
}

impl UnifiedCore {
    /// No routing snapshot, node credentials or profile identifiers are sent to GitHub.
    pub(crate) fn check_release(
        &self,
        proxy: String,
    ) -> JoinHandle<Result<(Check, UpdateRoute), Fault>> {
        let data_dir = self.data_dir.clone();
        self.runtime().spawn(async move {
            let target = tokio::task::spawn_blocking(install::target)
                .await
                .map_err(|_| Fault::Storage)??;
            let found = transport::latest(&proxy, target).await?;
            // Whatever was kept has been installed by now.
            if matches!(found.0, Check::Current(_)) {
                let _ = tokio::task::spawn_blocking(move || cache::clear(&data_dir)).await;
            }
            Ok(found)
        })
    }

    /// The package for `asset` that an earlier download left, still matching.
    pub(crate) fn kept_release(&self, asset: Asset) -> JoinHandle<Option<Download>> {
        let data_dir = self.data_dir.clone();
        self.runtime()
            .spawn_blocking(move || cache::reuse(&data_dir, &asset))
    }

    /// Only accepts an asset selected and validated by the release parser.
    pub(crate) fn download_release(
        &self,
        proxy: String,
        asset: Asset,
        preferred: Option<UpdateRoute>,
        transfer: Arc<Transfer>,
    ) -> JoinHandle<Result<(Download, UpdateRoute), Fault>> {
        let data_dir = self.data_dir.clone();
        self.runtime().spawn(async move {
            let (download, route) =
                transport::download(&proxy, asset, preferred, &transfer).await?;
            tokio::task::spawn_blocking(move || {
                // Failing to keep a copy only costs a second download.
                if let Err(error) = cache::keep(&data_dir, &download) {
                    tracing::debug!(%error, "update package not kept");
                }
                (download, route)
            })
            .await
            .map_err(|_| Fault::Storage)
        })
    }

    /// A separate, explicitly confirmed action, never called by the downloader.
    /// `engine_running` is `None` when the program must not be started again.
    pub(crate) fn install_release(
        &self,
        download: Download,
        engine_running: Option<bool>,
    ) -> JoinHandle<Result<(), Fault>> {
        let restart = engine_running.map(|engine_running| Restart {
            engine_running,
            data_dir: (self.data_dir != crate::core::cli::default_data_dir())
                .then(|| self.data_dir.clone()),
        });
        self.runtime()
            .spawn_blocking(move || download.install(restart.as_ref()))
    }
}

/// Lower-case hex of a digest, as release manifests publish it.
fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
