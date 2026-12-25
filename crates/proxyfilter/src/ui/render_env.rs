//! Read-only detection of remote, software-rendered, compositor-less, and
//! accessibility-constrained desktop environments across Windows, Linux, and macOS.
//!
//! Normal local GPU desktops keep full Mica/Acrylic, gradients, and motion.
//! Constrained environments (RDP, WARP/llvmpipe, no X11 compositor, missing
//! `/dev/dri/renderD*`, or OS Reduce Transparency) automatically resolve
//! `BackdropChoice::Auto` to flat `Solid` and disable expensive animations and
//! full-window pixel capture.
//!
//! Users can override automatic detection with `PROXYFILTER_LOW_OVERHEAD=1`
//! (force low-overhead) or `PROXYFILTER_LOW_OVERHEAD=0` (force full effects).

use std::sync::OnceLock;

/// Snapshot of runtime rendering constraints probed once at startup.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct RenderEnv {
    /// RDP, SSH X11 forwarding, or other remote display session.
    pub(crate) remote_session: bool,
    /// Software GPU / basic virtual display adapter (WARP, llvmpipe, lavapipe, no DRI node).
    pub(crate) software_renderer: bool,
    /// X11 session without an active `_NET_WM_CM_S*` compositing manager.
    pub(crate) no_compositor: bool,
    /// OS-level "Reduce transparency" / disabled advanced visual effects.
    pub(crate) reduce_transparency: bool,
    /// OS-level "Reduce motion" / disabled client-area animations.
    pub(crate) reduce_motion: bool,
    /// Optional explicit override from `PROXYFILTER_LOW_OVERHEAD`.
    pub(crate) override_low_overhead: Option<bool>,
}

impl RenderEnv {
    /// Whether the shell should drop expensive blur, gradients, shadows, pixel
    /// capture, and non-essential animations to protect CPU and remote bandwidth.
    pub(crate) fn low_overhead(self) -> bool {
        if let Some(forced) = self.override_low_overhead {
            return forced;
        }
        self.remote_session
            || self.software_renderer
            || self.no_compositor
            || self.reduce_transparency
    }
}

/// Process-wide cached environment snapshot.
pub(crate) fn current() -> RenderEnv {
    static ENV: OnceLock<RenderEnv> = OnceLock::new();
    *ENV.get_or_init(probe)
}

/// Convenience check used by `appearance`, `palette`, `updates`, and `lifecycle`.
pub(crate) fn low_overhead() -> bool {
    current().low_overhead()
}

/// Whether the OS asks applications to suppress non-essential motion.
pub(crate) fn system_reduce_motion() -> bool {
    current().reduce_motion
}

/// Parse `PROXYFILTER_LOW_OVERHEAD` style boolean env values.
pub(crate) fn parse_bool_env(raw: &str) -> Option<bool> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" | "on" => Some(true),
        "0" | "false" | "no" | "off" => Some(false),
        _ => None,
    }
}

/// Known pure-CPU / basic virtual display adapter names reported on Windows VPS
/// and headless VM images (case-insensitive substring match).
#[cfg_attr(not(any(windows, target_os = "linux", test)), allow(dead_code))]
pub(crate) fn is_software_adapter_name(name: &str) -> bool {
    const PATTERNS: &[&[&str]] = &[
        &["microsoft", "basic", "display"],
        &["microsoft", "basic", "render"],
        &["microsoft", "remote", "display"],
        &["microsoft", "hyper-v", "video"],
    ];
    let lower = name.to_ascii_lowercase();
    PATTERNS
        .iter()
        .any(|parts| lower.contains(&parts.join(" ")))
}

/// Known Mesa software renderer driver override tokens on Linux.
#[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
pub(crate) fn is_software_mesa_driver(name: &str) -> bool {
    let lower = name.trim().to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "llvmpipe" | "softpipe" | "swrast" | "lavapipe" | "kms_swrast"
    )
}

/// Known software adapter names reported via WSLg's `MESA_D3D12_DEFAULT_ADAPTER_NAME`.
#[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
pub(crate) fn is_d3d12_software_adapter(name: &str) -> bool {
    let lower = name.trim().to_ascii_lowercase();
    is_software_adapter_name(&lower) || lower.contains("warp") || lower.contains("swiftshader")
}

/// Evaluate Linux/WSLg software-rendering heuristics without spawning external probes.
#[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
pub(crate) fn is_linux_software_renderer(
    libgl_sw: bool,
    mesa_override: Option<&str>,
    gallium_driver: Option<&str>,
    d3d12_adapter: Option<&str>,
    is_wsl: bool,
    has_dri_render: bool,
) -> bool {
    let is_d3d12 = |val: &str| val.trim().eq_ignore_ascii_case("d3d12");
    libgl_sw
        || !has_dri_render
        || mesa_override.is_some_and(is_software_mesa_driver)
        || gallium_driver.is_some_and(is_software_mesa_driver)
        || d3d12_adapter.is_some_and(is_d3d12_software_adapter)
        || (is_wsl && (mesa_override.is_some_and(is_d3d12) || gallium_driver.is_some_and(is_d3d12)))
}

/// Bounded X11 compositor query so a hung or unreachable `DISPLAY` cannot stall startup.
#[cfg(target_os = "linux")]
fn probe_x11_no_compositor() -> bool {
    use x11rb::protocol::xproto::ConnectionExt;

    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    let spawned = std::thread::Builder::new()
        .name("proxyfilter-x11-probe".into())
        .spawn(move || {
            let no_cm = std::panic::catch_unwind(|| {
                x11rb::connect(None)
                    .ok()
                    .and_then(|(conn, screen)| {
                        let name = format!("_NET_WM_CM_S{screen}");
                        let atom = conn
                            .intern_atom(false, name.as_bytes())
                            .ok()?
                            .reply()
                            .ok()?
                            .atom;
                        let owner = conn.get_selection_owner(atom).ok()?.reply().ok()?.owner;
                        Some(owner == 0)
                    })
                    .unwrap_or(true)
            })
            .unwrap_or(true);
            let _ = tx.send(no_cm);
        });
    if spawned.is_err() {
        return true;
    }
    rx.recv_timeout(std::time::Duration::from_millis(250))
        .unwrap_or(true)
}

/// Whether Linux has any usable GUI display socket variable set.
#[cfg(target_os = "linux")]
pub(crate) fn has_linux_display() -> bool {
    let non_empty = |key: &str| std::env::var_os(key).is_some_and(|v| !v.is_empty());
    non_empty("WAYLAND_DISPLAY") || non_empty("DISPLAY")
}

fn env_override() -> Option<bool> {
    std::env::var("PROXYFILTER_LOW_OVERHEAD")
        .ok()
        .as_deref()
        .and_then(parse_bool_env)
}

#[cfg(windows)]
fn probe() -> RenderEnv {
    use windows::UI::ViewManagement::UISettings;
    use windows_sys::Win32::Graphics::Gdi::{EnumDisplayDevicesW, DISPLAY_DEVICEW};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetSystemMetrics, SystemParametersInfoW, SM_REMOTESESSION, SPI_GETCLIENTAREAANIMATION,
    };

    let session_is_rdp = std::env::var("SESSIONNAME")
        .ok()
        .is_some_and(|s| s.to_ascii_uppercase().starts_with("RDP-"));
    // SAFETY: `GetSystemMetrics` has no preconditions.
    let remote_session = session_is_rdp || unsafe { GetSystemMetrics(SM_REMOTESESSION) } != 0;

    let mut software_renderer = false;
    // Check primary active display adapter name; avoids creating a D3D device at startup.
    let mut device = DISPLAY_DEVICEW {
        cb: std::mem::size_of::<DISPLAY_DEVICEW>() as u32,
        ..Default::default()
    };
    // SAFETY: `cb` is set to the struct size and null `lpDevice` queries adapter 0.
    if unsafe { EnumDisplayDevicesW(std::ptr::null(), 0, &mut device, 0) } != 0 {
        let len = device
            .DeviceString
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(device.DeviceString.len());
        let name = String::from_utf16_lossy(&device.DeviceString[..len]);
        software_renderer = is_software_adapter_name(&name);
    }

    let mut reduce_transparency = false;
    let mut reduce_motion = false;
    if let Ok(ui) = UISettings::new() {
        if let Ok(advanced) = ui.AdvancedEffectsEnabled() {
            reduce_transparency = !advanced;
        }
        if let Ok(anim) = ui.AnimationsEnabled() {
            reduce_motion = !anim;
        }
    }
    if !reduce_motion {
        let mut client_anim: i32 = 1;
        // SAFETY: `pvParam` points to a valid 4-byte `BOOL`.
        let ok = unsafe {
            SystemParametersInfoW(
                SPI_GETCLIENTAREAANIMATION,
                0,
                (&mut client_anim as *mut i32).cast(),
                0,
            )
        };
        if ok != 0 && client_anim == 0 {
            reduce_motion = true;
        }
    }

    RenderEnv {
        remote_session,
        software_renderer,
        no_compositor: false,
        reduce_transparency,
        reduce_motion,
        override_low_overhead: env_override(),
    }
}

#[cfg(target_os = "linux")]
fn probe() -> RenderEnv {
    let remote_session =
        std::env::var_os("SSH_CONNECTION").is_some() || std::env::var_os("SSH_CLIENT").is_some();

    let libgl_sw = std::env::var("LIBGL_ALWAYS_SOFTWARE")
        .ok()
        .as_deref()
        .and_then(parse_bool_env)
        .unwrap_or(false);
    let mesa_override = std::env::var("MESA_LOADER_DRIVER_OVERRIDE").ok();
    let gallium_driver = std::env::var("GALLIUM_DRIVER").ok();
    let d3d12_adapter = std::env::var("MESA_D3D12_DEFAULT_ADAPTER_NAME").ok();
    let is_wsl =
        std::env::var_os("WSL_DISTRO_NAME").is_some() || std::env::var_os("WSL_INTEROP").is_some();
    let has_dri_render = std::fs::read_dir("/dev/dri").ok().is_some_and(|entries| {
        entries
            .flatten()
            .any(|e| e.file_name().to_string_lossy().starts_with("renderD"))
    });
    let software_renderer = is_linux_software_renderer(
        libgl_sw,
        mesa_override.as_deref(),
        gallium_driver.as_deref(),
        d3d12_adapter.as_deref(),
        is_wsl,
        has_dri_render,
    );

    let forced_x11 = std::env::var("XDG_SESSION_TYPE").is_ok_and(|v| v.eq_ignore_ascii_case("x11"))
        || std::env::var("WINIT_UNIX_BACKEND").is_ok_and(|v| v.eq_ignore_ascii_case("x11"));
    let on_x11 = std::env::var_os("DISPLAY").is_some_and(|v| !v.is_empty())
        && (forced_x11 || std::env::var_os("WAYLAND_DISPLAY").is_none_or(|v| v.is_empty()));
    let no_compositor = if !remote_session && on_x11 {
        probe_x11_no_compositor()
    } else {
        false
    };

    RenderEnv {
        remote_session,
        software_renderer,
        no_compositor,
        reduce_transparency: false,
        reduce_motion: false,
        override_low_overhead: env_override(),
    }
}

#[cfg(target_os = "macos")]
fn probe() -> RenderEnv {
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};

    let remote_session =
        std::env::var_os("SSH_CONNECTION").is_some() || std::env::var_os("SSH_CLIENT").is_some();

    let (reduce_transparency, reduce_motion) = {
        use objc2::runtime::Bool;
        // SAFETY: `NSWorkspace.sharedWorkspace` and both accessibility boolean
        // getters are public AppKit APIs since macOS 10.10 / 10.12.
        unsafe {
            let ws: *mut AnyObject = msg_send![class!(NSWorkspace), sharedWorkspace];
            if ws.is_null() {
                (false, false)
            } else {
                let ws_ref = &*ws;
                let rt: Bool = msg_send![ws_ref, accessibilityDisplayShouldReduceTransparency];
                let rm: Bool = msg_send![ws_ref, accessibilityDisplayShouldReduceMotion];
                (rt.as_bool(), rm.as_bool())
            }
        }
    };

    RenderEnv {
        remote_session,
        software_renderer: false,
        no_compositor: false,
        reduce_transparency,
        reduce_motion,
        override_low_overhead: env_override(),
    }
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
fn probe() -> RenderEnv {
    RenderEnv {
        override_low_overhead: env_override(),
        ..RenderEnv::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn low_overhead_respects_override_and_constraints() {
        let normal = RenderEnv::default();
        assert!(!normal.low_overhead());

        let rdp = RenderEnv {
            remote_session: true,
            ..RenderEnv::default()
        };
        assert!(rdp.low_overhead());
        assert!(!RenderEnv {
            override_low_overhead: Some(false),
            ..rdp
        }
        .low_overhead());
        assert!(RenderEnv {
            override_low_overhead: Some(true),
            ..normal
        }
        .low_overhead());
        assert!(RenderEnv {
            software_renderer: true,
            ..normal
        }
        .low_overhead());
        assert!(RenderEnv {
            no_compositor: true,
            ..normal
        }
        .low_overhead());
        assert!(RenderEnv {
            reduce_transparency: true,
            ..normal
        }
        .low_overhead());
    }

    #[test]
    fn matches_known_software_adapters_and_mesa_drivers() {
        assert!(is_software_adapter_name("Microsoft Basic Display Adapter"));
        assert!(is_software_adapter_name("Microsoft Basic Render Driver"));
        assert!(is_software_adapter_name("Microsoft Remote Display Adapter"));
        assert!(is_software_adapter_name("Microsoft Hyper-V Video"));
        assert!(!is_software_adapter_name("NVIDIA GeForce RTX 4070"));
        assert!(!is_software_adapter_name("AMD Radeon RX 7800 XT"));

        assert!(is_software_mesa_driver("llvmpipe"));
        assert!(is_software_mesa_driver("LAVAPIPE"));
        assert!(is_software_mesa_driver("softpipe"));
        assert!(!is_software_mesa_driver("radeonsi"));
        assert!(!is_software_mesa_driver("iris"));
    }

    #[test]
    fn linux_software_renderer_handles_wslg_d3d12_and_missing_dri() {
        assert!(!is_linux_software_renderer(
            false, None, None, None, false, true
        ));
        assert!(is_linux_software_renderer(
            false, None, None, None, false, false
        ));
        assert!(is_linux_software_renderer(
            true, None, None, None, false, true
        ));
        assert!(is_linux_software_renderer(
            false,
            Some("llvmpipe"),
            None,
            None,
            false,
            true
        ));
        assert!(is_linux_software_renderer(
            false,
            None,
            Some("d3d12"),
            None,
            true,
            true
        ));
        assert!(is_linux_software_renderer(
            false,
            None,
            None,
            Some("Microsoft Basic Render Driver"),
            false,
            true
        ));
        assert!(is_d3d12_software_adapter("WARP"));
        assert!(is_d3d12_software_adapter("SwiftShader Device"));
        assert!(!is_d3d12_software_adapter("NVIDIA GeForce RTX 4070"));
    }

    #[test]
    fn bool_env_parsing_handles_common_tokens() {
        assert_eq!(parse_bool_env("1"), Some(true));
        assert_eq!(parse_bool_env(" true "), Some(true));
        assert_eq!(parse_bool_env("ON"), Some(true));
        assert_eq!(parse_bool_env("0"), Some(false));
        assert_eq!(parse_bool_env("No"), Some(false));
        assert_eq!(parse_bool_env("off"), Some(false));
        assert_eq!(parse_bool_env("maybe"), None);
    }
}
