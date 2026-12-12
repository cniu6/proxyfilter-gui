use anyhow::Result;
use proxyfiter_core::{AutostartConfig, ImplementationStage};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlatformCapabilities {
    pub os_name: &'static str,
    pub autostart_mechanism: &'static str,
    pub tray_supported: bool,
    pub service_mechanism: &'static str,
    pub system_proxy_mechanism: &'static str,
    pub is_elevated: bool,
}

/// Cross-platform OS lifecycle abstraction (autostart, tray, system service, system proxy).
/// Pre-registered so future OS-specific implementations plug in without breaking callers.
pub trait PlatformHooks: Send + Sync {
    fn capabilities(&self) -> PlatformCapabilities;
    fn stage(&self) -> ImplementationStage;
    fn check_autostart_enabled(&self) -> bool;
    fn apply_autostart(&self, cfg: &AutostartConfig) -> Result<String>;
}

#[cfg(target_os = "windows")]
pub struct WindowsPlatform;

#[cfg(target_os = "windows")]
impl PlatformHooks for WindowsPlatform {
    fn capabilities(&self) -> PlatformCapabilities {
        PlatformCapabilities {
            os_name: "Windows",
            autostart_mechanism: "HKCU\\...\\Run / Task Scheduler (高权限免 UAC)",
            tray_supported: true,
            service_mechanism: "Windows SCM (OpenSCManager / CreateServiceW)",
            system_proxy_mechanism: "WinINET InternetSetOptionW + HKCU Internet Settings",
            is_elevated: false,
        }
    }

    fn stage(&self) -> ImplementationStage {
        ImplementationStage::PreRegisteredStub
    }

    fn check_autostart_enabled(&self) -> bool {
        false
    }

    fn apply_autostart(&self, cfg: &AutostartConfig) -> Result<String> {
        Ok(format!(
            "[预留接口] 已保存 Windows 自启动偏好 (开机启动={}, 托盘最小化={}, 后台服务={})；真实注册表/计划任务写入将在后续版本启用。",
            cfg.launch_on_login, cfg.start_minimized_to_tray, cfg.run_as_system_service
        ))
    }
}

#[cfg(target_os = "macos")]
pub struct MacOsPlatform;

#[cfg(target_os = "macos")]
impl PlatformHooks for MacOsPlatform {
    fn capabilities(&self) -> PlatformCapabilities {
        PlatformCapabilities {
            os_name: "macOS",
            autostart_mechanism: "LaunchAgents / SMAppService",
            tray_supported: true,
            service_mechanism: "launchd Daemon + NETransparentProxyProvider",
            system_proxy_mechanism: "scutil / networksetup",
            is_elevated: false,
        }
    }

    fn stage(&self) -> ImplementationStage {
        ImplementationStage::PreRegisteredStub
    }

    fn check_autostart_enabled(&self) -> bool {
        false
    }

    fn apply_autostart(&self, cfg: &AutostartConfig) -> Result<String> {
        Ok(format!(
            "[预留接口] 已保存 macOS LaunchAgents 自启动偏好 (开机启动={})。",
            cfg.launch_on_login
        ))
    }
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
pub struct LinuxPlatform;

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
impl PlatformHooks for LinuxPlatform {
    fn capabilities(&self) -> PlatformCapabilities {
        PlatformCapabilities {
            os_name: "Linux",
            autostart_mechanism: "XDG ~/.config/autostart/*.desktop",
            tray_supported: true,
            service_mechanism: "systemd user/system unit + eBPF/nftables",
            system_proxy_mechanism: "gsettings / http_proxy env",
            is_elevated: false,
        }
    }

    fn stage(&self) -> ImplementationStage {
        ImplementationStage::PreRegisteredStub
    }

    fn check_autostart_enabled(&self) -> bool {
        false
    }

    fn apply_autostart(&self, cfg: &AutostartConfig) -> Result<String> {
        Ok(format!(
            "[预留接口] 已保存 Linux XDG/systemd 自启动偏好 (开机启动={})。",
            cfg.launch_on_login
        ))
    }
}

pub fn current_platform() -> Arc<dyn PlatformHooks> {
    #[cfg(target_os = "windows")]
    {
        Arc::new(WindowsPlatform)
    }
    #[cfg(target_os = "macos")]
    {
        Arc::new(MacOsPlatform)
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        Arc::new(LinuxPlatform)
    }
}
