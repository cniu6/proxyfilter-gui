//! Windows NDIS capture through the WinpkFilter driver (`ndisrd.sys`), which
//! sits below the IP stack. The driver is NT KERNEL's, not under this project's
//! licence and for non-commercial use; the packages carry its official
//! installer and [`install`] runs it on first use. The NAT itself is the one the
//! WinDivert engine uses, see [`crate::windivert_engine`].

#[cfg(windows)]
pub(crate) mod driver;
// Not in the web page, which has no packet NAT to take its checksums from.
#[cfg(not(target_arch = "wasm32"))]
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) mod frame;
#[cfg(windows)]
pub(crate) mod install;

/// Service and device name of the official driver.
#[cfg(windows)]
pub(crate) const DRIVER_NAME: &str = "NDISRD";

/// Where the official signed installer is published.
pub(crate) const DRIVER_DOWNLOAD: &str = "https://www.ntkernel.com/windows-packet-filter/download/";

/// Whether the driver is installed and answering. Changes nothing.
pub(crate) fn driver_installed() -> bool {
    #[cfg(windows)]
    {
        driver::installed()
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// Whether the driver can be installed by this program when it is missing.
pub(crate) fn installer_bundled() -> bool {
    #[cfg(windows)]
    {
        install::bundled()
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// Where installing the driver has got to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NdisStage {
    /// Checking the installer against the pinned release.
    Verifying,
    /// Windows Installer is running; the network drops for a moment.
    Installing,
    /// Waiting for the network adapters to come back.
    Network,
    /// Waiting for the new driver to answer.
    Starting,
}

/// Whether starting the NDIS mode would first have to install its driver.
pub fn ndis_driver_missing() -> bool {
    !driver_installed() && installer_bundled()
}

/// Install the bundled driver, reporting each stage. Needs administrator
/// rights and blocks for as long as Windows Installer takes.
pub fn install_ndis_driver(stage: &dyn Fn(NdisStage)) -> anyhow::Result<()> {
    #[cfg(windows)]
    {
        install::ensure_driver(stage)
    }
    #[cfg(not(windows))]
    {
        let _ = stage;
        anyhow::bail!("NDIS 驱动只能装在 Windows 上")
    }
}

/// Remove the driver if this program installed it; `false` when there was
/// nothing of ours. For the uninstaller; needs administrator rights.
pub fn remove_bundled_driver() -> anyhow::Result<bool> {
    #[cfg(windows)]
    {
        install::remove_driver()
    }
    #[cfg(not(windows))]
    {
        Ok(false)
    }
}
