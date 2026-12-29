//! Why a mode cannot be turned on here, what can be installed to change that,
//! and how such a mode looks: its whole block is shaded and its text faded,
//! with the reason and the install button left at full strength.
use super::InstallRequest;
use crate::i18n::engines as tr;
use crate::ui::mode_icons::mode_icon;
use crate::ui::widgets::control::ControlExt;
use crate::ui::{palette, Confirm, ProxyFilterApp};
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::{theme::ActiveTheme, Sizable};
use gpui_kit::*;
use proxyfilter_core::EngineMode;
use proxyfilter_engine::{
    assess_engine, missing_dependencies, Dependency, EngineDescriptor, EngineReadiness,
    HostEnvironment, ReadinessLevel,
};

/// How much of a blocked mode's text and controls shows through.
pub(super) const FADED: f32 = 0.45;

/// The words for a readiness level.
pub(super) fn readiness_label(readiness: &EngineReadiness) -> String {
    match readiness.level {
        ReadinessLevel::Ready => tr::ready_ready().to_owned(),
        ReadinessLevel::NeedsElevation => tr::ready_admin().to_owned(),
        // A file to add is named; a driver to install has no file name.
        ReadinessLevel::MissingDriver => readiness
            .search_hint
            .as_deref()
            .and_then(driver_file)
            .map(tr::host_driver_missing)
            .unwrap_or_else(|| tr::ready_driver().to_owned()),
        ReadinessLevel::MissingComponent => readiness
            .search_hint
            .as_deref()
            .map(tr::host_driver_missing)
            .unwrap_or_else(|| tr::unavailable().to_owned()),
        ReadinessLevel::BlockedByPolicy => tr::ready_policy().to_owned(),
        ReadinessLevel::UnsupportedOs => tr::ready_unsupported().to_owned(),
    }
}

fn driver_file(hint: &str) -> Option<&str> {
    let name = hint.rsplit('/').next()?;
    (name.ends_with(".dll") || name.ends_with(".sys")).then_some(name)
}

/// Compute `(blocker, fix)` in one readiness pass reusing the cached `missing_deps`.
pub(super) fn inspect(
    desc: &EngineDescriptor,
    env: &HostEnvironment,
    missing_deps: &[Dependency],
) -> (Option<String>, Option<Fix>) {
    if !desc.stage.runnable() {
        return (Some(tr::reserved_layer().to_owned()), None);
    }
    let Some(readiness) = obstacle(desc.mode, env) else {
        return (None, None);
    };
    let label = readiness_label(&readiness);
    let reason = if needs_signed_build(desc.mode, &readiness.level) {
        tr::needs_signed_build(label)
    } else {
        label
    };
    let fix = fix_for(
        desc.mode,
        env.os_family,
        &readiness.level,
        readiness.search_hint.as_deref(),
    )
    .filter(|fix| *fix == Fix::Drivers || !missing_deps.is_empty());
    (Some(reason), fix)
}

/// `Some(reason)` when turning the mode on could only fail: it is not built
/// yet, or a driver, tool or system it needs is not there. Missing privileges
/// are not a reason, the app can ask for them.
pub(crate) fn blocker(desc: &EngineDescriptor, env: &HostEnvironment) -> Option<String> {
    if !desc.stage.runnable() {
        return Some(tr::reserved_layer().to_owned());
    }
    let readiness = obstacle(desc.mode, env)?;
    let label = readiness_label(&readiness);
    Some(if needs_signed_build(desc.mode, &readiness.level) {
        tr::needs_signed_build(label)
    } else {
        label
    })
}

/// The finding that keeps a built mode from starting, if one does.
fn obstacle(mode: EngineMode, env: &HostEnvironment) -> Option<EngineReadiness> {
    let mut readiness = assess_engine(mode, env);
    // Some checks stop at "needs administrator" before they look for the
    // driver, so look again as an administrator would.
    if readiness.level == ReadinessLevel::NeedsElevation {
        let mut admin = env.clone();
        admin.is_elevated = true;
        readiness = assess_engine(mode, &admin);
    }
    cannot_start(&readiness.level, env.arch).then_some(readiness)
}

/// Parts that only exist once their maker has had them signed by Microsoft or
/// Apple, so nothing here can fetch or install them.
fn needs_signed_build(mode: EngineMode, level: &ReadinessLevel) -> bool {
    matches!(
        (mode, level),
        (
            EngineMode::NetworkExtension,
            ReadinessLevel::MissingComponent
        )
    )
}

/// What the app can install to get a blocked mode going.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ui) enum Fix {
    /// Linux tools from the system's package manager.
    Packages,
    /// The signed Windows drivers, downloaded from their makers.
    Drivers,
    /// The NDIS driver's installer, run before switching to that mode.
    Ndis,
}

fn fix_for(mode: EngineMode, os: &str, level: &ReadinessLevel, hint: Option<&str>) -> Option<Fix> {
    match (os, level) {
        ("linux", ReadinessLevel::MissingComponent) => {
            matches!(hint?, "iproute2" | "nft" | "/dev/net/tun").then_some(Fix::Packages)
        }
        ("windows", ReadinessLevel::MissingDriver) => {
            let downloadable = mode == EngineMode::NdisFilter
                || matches!(driver_file(hint?), Some("wintun.dll" | "WinDivert.dll"));
            downloadable.then_some(Fix::Drivers)
        }
        _ => None,
    }
}

/// The button that opens the install dialog for `fix`.
pub(super) fn install_button(
    id: impl Into<ElementId>,
    fix: Fix,
    app: &ProxyFilterApp,
    cx: &Context<ProxyFilterApp>,
) -> Button {
    let busy = match fix {
        Fix::Packages => app.deps_installing,
        Fix::Drivers => app.drivers_downloading,
        Fix::Ndis => app.ndis_installing,
    };
    Button::new(id)
        .dense()
        .primary()
        .text_label(if busy {
            tr::console_progress()
        } else {
            tr::install_btn()
        })
        .on_click(cx.listener(move |app, _, _, cx| {
            app.confirm = Some(match fix {
                _ if busy => Confirm::InstallConsole,
                Fix::Packages => Confirm::InstallDependencies(InstallRequest::new(
                    missing_dependencies(&app.host_env),
                    app.host_env.is_elevated,
                )),
                Fix::Drivers => Confirm::InstallDrivers,
                Fix::Ndis => Confirm::InstallNdis,
            });
            cx.notify();
        }))
}

/// A policy block is final on ARM64, where no driver or hook exists; elsewhere
/// it is only a warning that Windows may refuse the driver.
fn cannot_start(level: &ReadinessLevel, arch: &str) -> bool {
    match level {
        ReadinessLevel::MissingDriver
        | ReadinessLevel::MissingComponent
        | ReadinessLevel::UnsupportedOs => true,
        ReadinessLevel::BlockedByPolicy => arch == "aarch64",
        ReadinessLevel::Ready | ReadinessLevel::NeedsElevation => false,
    }
}

/// The darker fill behind a blocked mode.
pub(super) fn shade(cx: &App) -> Hsla {
    let theme = cx.theme();
    if theme.is_dark() {
        black().opacity(0.34)
    } else {
        theme.foreground.opacity(0.09)
    }
}

/// The square that carries a mode's icon; lit while the mode is on.
pub(super) fn icon_tile(mode: EngineMode, on: bool, blocked: bool, cx: &App) -> Div {
    let theme = cx.theme();
    let (fill, ink) = if on {
        (
            palette::status_tint(theme.primary, theme.is_dark()),
            theme.primary,
        )
    } else {
        (theme.muted.opacity(0.6), theme.foreground)
    };
    div()
        .w(px(32.))
        .h(px(32.))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(8.))
        .bg(fill)
        .text_color(ink)
        .child(mode_icon(mode).with_size(px(18.)).text_color(ink))
        .opacity(if blocked && !on { FADED } else { 1. })
}

#[cfg(test)]
mod tests {
    use super::{cannot_start, fix_for, readiness_label, Fix};
    use crate::i18n::{engines as tr, with_locale, Locale};
    use proxyfilter_core::EngineMode;
    use proxyfilter_engine::{EngineReadiness, ReadinessLevel};

    #[test]
    fn only_a_missing_part_blocks_a_mode() {
        use ReadinessLevel::*;
        for level in [MissingDriver, MissingComponent, UnsupportedOs] {
            assert!(cannot_start(&level, "x86_64"));
        }
        for level in [Ready, NeedsElevation, BlockedByPolicy] {
            assert!(!cannot_start(&level, "x86_64"));
        }
        assert!(cannot_start(&BlockedByPolicy, "aarch64"));
    }

    #[test]
    fn only_what_can_be_fetched_offers_an_install() {
        use ReadinessLevel::{MissingComponent, MissingDriver};
        let tun = EngineMode::Tun;
        for hint in ["iproute2", "nft", "/dev/net/tun"] {
            let fix = fix_for(tun, "linux", &MissingComponent, Some(hint));
            assert_eq!(fix, Some(Fix::Packages));
        }
        for hint in ["cgroup v2", "/sbin/pfctl"] {
            assert_eq!(fix_for(tun, "linux", &MissingComponent, Some(hint)), None);
        }
        let divert = Some("drivers/amd64/WinDivert.dll");
        let fix = fix_for(EngineMode::WinDivert, "windows", &MissingDriver, divert);
        assert_eq!(fix, Some(Fix::Drivers));
        let page = Some("https://example.com/driver");
        let fix = fix_for(EngineMode::NdisFilter, "windows", &MissingDriver, page);
        assert_eq!(fix, Some(Fix::Drivers));
    }

    #[test]
    fn a_missing_driver_is_named_by_its_file() {
        let readiness = |hint: Option<&str>| EngineReadiness {
            mode: EngineMode::WinDivert,
            level: ReadinessLevel::MissingDriver,
            reason: String::new(),
            search_hint: hint.map(str::to_owned),
        };
        with_locale(Locale::En, || {
            let file = readiness_label(&readiness(Some("drivers/amd64/WinDivert.dll")));
            assert_eq!(file, "WinDivert.dll missing");
            let url = readiness_label(&readiness(Some("https://example.com/driver")));
            assert_eq!(url, tr::ready_driver());
            assert_eq!(readiness_label(&readiness(None)), tr::ready_driver());
        });
    }
}
