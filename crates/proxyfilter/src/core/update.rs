//! Desktop release checks are independent of the traffic engine and its routing policy.
pub(crate) mod install;
mod release;
#[cfg(test)]
mod tests;
mod transport;

use super::UnifiedCore;
use std::sync::{atomic::AtomicU64, Arc};
use tokio::task::JoinHandle;

const REPO: &str = env!("CARGO_PKG_REPOSITORY");
const MAX_ASSET: u64 = 256 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Installer,
    Portable,
}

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

/// The only information the UI or the journal sees when a worker fails.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Fault {
    Proxy,
    Network,
    RateLimit,
    Metadata,
    InvalidAsset,
    Storage,
    Elevated,
    Install,
}

impl Fault {
    pub(crate) fn code(self) -> &'static str {
        match self {
            Self::Proxy => "PF5401",
            Self::Network => "PF5402",
            Self::RateLimit => "PF5403",
            Self::Metadata => "PF5404",
            Self::InvalidAsset => "PF5405",
            Self::Storage => "PF5406",
            Self::Elevated => "PF5407",
            Self::Install => "PF5408",
        }
    }
}

/// The route that actually served an update check or download.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum UpdateRoute {
    Direct,
    Proxy,
    Mirror(String),
}

pub(crate) enum Check {
    Unpublished,
    Current(String),
    Available(Release),
}

pub(crate) struct Release {
    pub(crate) version: String,
    pub(crate) notes: String,
    pub(crate) asset: Option<Asset>,
}

#[derive(Clone)]
pub(crate) struct Asset {
    pub(crate) kind: Kind,
    pub(crate) size: u64,
    name: String,
    url: String,
    digest: String,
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
        self.runtime().spawn(async move {
            let target = tokio::task::spawn_blocking(install::target)
                .await
                .map_err(|_| Fault::Storage)??;
            transport::latest(&proxy, target).await
        })
    }

    /// Only accepts an asset selected and validated by the release parser.
    pub(crate) fn download_release(
        &self,
        proxy: String,
        asset: Asset,
        preferred: Option<UpdateRoute>,
        count: Arc<AtomicU64>,
    ) -> JoinHandle<Result<(Download, UpdateRoute), Fault>> {
        self.runtime()
            .spawn(async move { transport::download(&proxy, asset, preferred, &count).await })
    }

    /// A separate, explicitly confirmed action, never called by the downloader.
    pub(crate) fn install_release(&self, download: Download) -> JoinHandle<Result<(), Fault>> {
        self.runtime().spawn_blocking(move || download.install())
    }
}

/// Lower-case hex of a digest, as release manifests publish it.
fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
