//! Read-only OS diagnostics. Autostart preferences live in the application's
//! configuration and do not authorize or imply system registration.
use anyhow::Result;
use proxyfilter_core::{AutostartConfig, ImplementationStage};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

#[cfg(windows)]
mod windows_status;

/// Attach a GUI-subsystem executable to its invoking console for explicit CLI mode.
/// Fails if the caller has no console or the process is already attached.
#[cfg(windows)]
pub fn attach_parent_console() -> Result<()> {
    use windows::Win32::System::Console::{AttachConsole, ATTACH_PARENT_PROCESS};
    unsafe {
        AttachConsole(ATTACH_PARENT_PROCESS)?;
    }
    Ok(())
}

/// Lifecycle integrations available in this build. Unsupported controls stay disabled.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlatformCapabilities {
    pub os_name: &'static str,
    pub autostart_mechanism: &'static str,
    pub tray_supported: bool,
    pub service_mechanism: &'static str,
    pub system_proxy_mechanism: &'static str,
    /// Compatibility flag. Use `PlatformHooks::elevation_state` for an unknown result.
    pub is_elevated: bool,
}

/// Unsupported platforms and failed queries are distinct from a verified negative result.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlatformState {
    Enabled,
    Disabled,
    Unknown,
    Unsupported,
}

impl PlatformState {
    fn value(self) -> Option<bool> {
        match self {
            Self::Enabled => Some(true),
            Self::Disabled => Some(false),
            Self::Unknown | Self::Unsupported => None,
        }
    }
}

/// Cross-platform OS lifecycle abstraction. Current hooks never modify OS state.
pub trait PlatformHooks: Send + Sync {
    /// Describe what this build actually exposes on the current platform.
    fn capabilities(&self) -> PlatformCapabilities;
    /// Lifecycle changes are reserved even when read-only queries are available.
    fn stage(&self) -> ImplementationStage {
        ImplementationStage::PreRegisteredStub
    }
    /// Inspect only this program's registration, without assuming the OS will launch it.
    fn autostart_state(&self) -> PlatformState {
        PlatformState::Unsupported
    }
    /// Query actual process elevation if supported.
    fn elevation_state(&self) -> PlatformState {
        PlatformState::Unsupported
    }
    /// A boolean value is available only for successful queries.
    fn autostart_status(&self) -> Option<bool> {
        self.autostart_state().value()
    }
    /// A boolean value is available only for successful queries.
    fn elevation_status(&self) -> Option<bool> {
        self.elevation_state().value()
    }
    /// Compatibility helper. Only a matching registration returns true.
    fn check_autostart_enabled(&self) -> bool {
        self.autostart_status() == Some(true)
    }
    /// OS writes are unavailable. Save user preferences via the config store instead.
    fn apply_autostart(&self, _cfg: &AutostartConfig) -> Result<String> {
        Err(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "本版本只支持保存偏好，未更改系统自启动设置",
        )
        .into())
    }
}

fn describe(os_name: &'static str, autostart_mechanism: &'static str) -> PlatformCapabilities {
    PlatformCapabilities {
        os_name,
        autostart_mechanism,
        tray_supported: false,
        service_mechanism: "未实现",
        system_proxy_mechanism: "未实现",
        is_elevated: false,
    }
}

/// Windows exposes read-only Run value and process elevation diagnostics.
#[cfg(windows)]
pub struct WindowsPlatform;

#[cfg(windows)]
impl PlatformHooks for WindowsPlatform {
    fn capabilities(&self) -> PlatformCapabilities {
        PlatformCapabilities {
            is_elevated: self.elevation_status() == Some(true),
            ..describe("Windows", "仅检查当前用户 Run 注册项（只读）")
        }
    }
    fn elevation_state(&self) -> PlatformState {
        windows_status::elevation()
    }
    fn autostart_state(&self) -> PlatformState {
        windows_status::registration()
    }
}

/// Reserved macOS lifecycle integrations.
#[cfg(target_os = "macos")]
pub struct MacOsPlatform;

#[cfg(target_os = "macos")]
impl PlatformHooks for MacOsPlatform {
    fn capabilities(&self) -> PlatformCapabilities {
        describe("macOS", "仅保存偏好")
    }
}

/// Reserved Linux lifecycle integrations.
#[cfg(target_os = "linux")]
pub struct LinuxPlatform;

#[cfg(target_os = "linux")]
impl PlatformHooks for LinuxPlatform {
    fn capabilities(&self) -> PlatformCapabilities {
        describe("Linux", "仅保存偏好")
    }
}

#[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
struct UnsupportedPlatform;

#[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
impl PlatformHooks for UnsupportedPlatform {
    fn capabilities(&self) -> PlatformCapabilities {
        describe(std::env::consts::OS, "不支持")
    }
}

/// Select hooks for the actual build target without assuming unknown targets are Linux.
pub fn current_platform() -> Arc<dyn PlatformHooks> {
    #[cfg(windows)]
    let platform = WindowsPlatform;
    #[cfg(target_os = "macos")]
    let platform = MacOsPlatform;
    #[cfg(target_os = "linux")]
    let platform = LinuxPlatform;
    #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
    let platform = UnsupportedPlatform;
    Arc::new(platform)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_and_unsupported_are_not_disabled() {
        assert_eq!(PlatformState::Unknown.value(), None);
        assert_eq!(PlatformState::Unsupported.value(), None);
        assert_eq!(PlatformState::Disabled.value(), Some(false));
        assert_eq!(PlatformState::Enabled.value(), Some(true));
    }

    #[test]
    fn hooks_do_not_report_writes_or_unimplemented_tray() {
        let platform = current_platform();
        assert!(!platform.capabilities().tray_supported);
        let error = platform
            .apply_autostart(&AutostartConfig::default())
            .unwrap_err();
        assert_eq!(
            error.downcast_ref::<std::io::Error>().unwrap().kind(),
            std::io::ErrorKind::Unsupported
        );
        #[cfg(not(windows))]
        assert_eq!(platform.autostart_state(), PlatformState::Unsupported);
        #[cfg(windows)]
        {
            assert_ne!(platform.autostart_state(), PlatformState::Unsupported);
            assert!(platform.elevation_status().is_some());
        }
    }
}
