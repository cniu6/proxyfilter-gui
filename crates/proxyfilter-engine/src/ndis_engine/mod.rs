//! Windows NDIS capture through the WinpkFilter driver (`ndisrd.sys`), which
//! sits below the IP stack. The driver is free for non-commercial use only and
//! is not ours to redistribute, so the user installs it; without it this engine
//! reports the component as missing. The NAT itself is the one the WinDivert
//! engine uses, see [`crate::windivert_engine`]. Not part of the Windows 7
//! package.

#[cfg(all(windows, not(target_vendor = "win7")))]
pub(crate) mod driver;
#[cfg_attr(not(all(windows, not(target_vendor = "win7"))), allow(dead_code))]
pub(crate) mod frame;

/// Service and device name of the official driver.
#[cfg(all(windows, not(target_vendor = "win7")))]
pub(crate) const DRIVER_NAME: &str = "NDISRD";

/// Where the official signed installer is published.
pub(crate) const DRIVER_DOWNLOAD: &str = "https://www.ntkernel.com/windows-packet-filter/download/";

/// Whether the driver is installed and answering. Changes nothing.
pub(crate) fn driver_installed() -> bool {
    #[cfg(all(windows, not(target_vendor = "win7")))]
    {
        driver::installed()
    }
    #[cfg(not(all(windows, not(target_vendor = "win7"))))]
    {
        false
    }
}
