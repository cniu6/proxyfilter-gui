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
