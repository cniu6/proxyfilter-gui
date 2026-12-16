//! Which modes this operating system offers, in the order the page lists them,
//! and the alternatives that are planned but not built yet.
//!
//! The page shows only modes that can work on the running system. TUN comes
//! first because it covers every app without opening a port; the local port
//! (with optional 1-click OS system proxy) is an opt-in alternative.
use crate::i18n::engines as tr;
use proxyfilter_core::{EngineMode, DEFAULT_ENGINE};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum HostOs {
    Windows,
    Linux,
    MacOs,
    Other,
}

impl HostOs {
    pub(super) fn current() -> Self {
        if cfg!(windows) {
            Self::Windows
        } else if cfg!(target_os = "linux") {
            Self::Linux
        } else if cfg!(target_os = "macos") {
            Self::MacOs
        } else {
            Self::Other
        }
    }

    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Windows => "Windows",
            Self::Linux => "Linux",
            Self::MacOs => "macOS",
            Self::Other => tr::os_other(),
        }
    }
}

/// Whether the page offers `mode` as an active switchable engine on `os`.
/// Unimplemented stubs (`WfpCalloutRedirect`, `WinsockHook`) are never shown as active switches.
pub(super) fn offered(mode: EngineMode, os: HostOs) -> bool {
    match mode {
        EngineMode::MixedInbound => true,
        EngineMode::Tun | EngineMode::DirectNic => os != HostOs::Other,
        EngineMode::WinDivert | EngineMode::WfpFirewall => os == HostOs::Windows,
        EngineMode::WfpCalloutRedirect | EngineMode::WinsockHook => false,
    }
}

/// Recommended first, then the other modes that open no port, then the opt-in
/// port mode, then ideas that are reserved.
pub(super) fn display_rank(mode: EngineMode) -> u8 {
    match mode {
        EngineMode::Tun => 0,
        EngineMode::WinDivert => 1,
        EngineMode::WfpFirewall => 2,
        EngineMode::DirectNic => 3,
        EngineMode::MixedInbound => 4,
        EngineMode::WfpCalloutRedirect => 5,
        EngineMode::WinsockHook => 6,
    }
}

pub(super) use crate::ui::opens_port;

pub(super) fn recommended(mode: EngineMode) -> bool {
    mode == DEFAULT_ENGINE
}

/// When to pick a mode and what it needs, under the list's how-it-works text.
pub(super) fn usage(mode: EngineMode) -> &'static str {
    match mode {
        EngineMode::Tun => tr::tun_use(),
        EngineMode::WinDivert => tr::divert_use(),
        EngineMode::WfpFirewall => tr::firewall_use(),
        EngineMode::WfpCalloutRedirect => tr::callout_use(),
        EngineMode::DirectNic => tr::nic_use(),
        EngineMode::WinsockHook => tr::hook_use(),
        EngineMode::MixedInbound => tr::mixed_use(),
    }
}

/// Researched or intentionally omitted alternatives for each system that are not active switches.
/// Returns `(title, description, status_badge)`.
pub(super) fn planned(os: HostOs) -> Vec<(&'static str, &'static str, &'static str)> {
    match os {
        HostOs::Windows => vec![
            (
                tr::callout_name(),
                tr::callout_detail(),
                tr::covered_badge(),
            ),
            (tr::hook_name(), tr::hook_detail(), tr::not_adopted_badge()),
        ],
        HostOs::Linux => vec![
            (
                tr::plan_nft_title(),
                tr::plan_nft_desc(),
                tr::planned_badge(),
            ),
            (
                tr::plan_ebpf_title(),
                tr::plan_ebpf_desc(),
                tr::planned_badge(),
            ),
        ],
        HostOs::MacOs => vec![
            (tr::plan_ne_title(), tr::plan_ne_desc(), tr::planned_badge()),
            (tr::plan_pf_title(), tr::plan_pf_desc(), tr::planned_badge()),
        ],
        HostOs::Other => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::{with_locale, Locale};

    const ALL: [EngineMode; 7] = [
        EngineMode::WfpCalloutRedirect,
        EngineMode::Tun,
        EngineMode::WinDivert,
        EngineMode::WfpFirewall,
        EngineMode::DirectNic,
        EngineMode::WinsockHook,
        EngineMode::MixedInbound,
    ];

    fn listed(os: HostOs) -> Vec<EngineMode> {
        let mut modes: Vec<_> = ALL.into_iter().filter(|m| offered(*m, os)).collect();
        modes.sort_by_key(|m| display_rank(*m));
        modes
    }

    #[test]
    fn each_system_lists_only_its_modes_with_tun_first() {
        use EngineMode::*;
        assert_eq!(
            listed(HostOs::Windows),
            [Tun, WinDivert, WfpFirewall, DirectNic, MixedInbound]
        );
        for os in [HostOs::Linux, HostOs::MacOs] {
            assert_eq!(listed(os), [Tun, DirectNic, MixedInbound]);
        }
        assert_eq!(listed(HostOs::Other), [MixedInbound]);
        assert!(recommended(Tun) && !recommended(MixedInbound));
        // The recommended default and zero-port DirectNIC never open a port; only Mixed does.
        assert!(
            !opens_port(Tun)
                && !opens_port(WinDivert)
                && !opens_port(WfpFirewall)
                && !opens_port(DirectNic)
        );
        assert!(opens_port(MixedInbound));
    }

    #[test]
    fn planned_alternatives_are_explained_in_every_language() {
        assert!(planned(HostOs::Other).is_empty());
        for os in [HostOs::Windows, HostOs::Linux, HostOs::MacOs] {
            for locale in [Locale::En, Locale::Zh] {
                let rows = with_locale(locale, || planned(os));
                assert_eq!(rows.len(), 2);
                assert!(rows
                    .iter()
                    .all(|(t, d, b)| !t.is_empty() && d.len() > 40 && !b.is_empty()));
            }
            let en = with_locale(Locale::En, || planned(os));
            let zh = with_locale(Locale::Zh, || planned(os));
            assert_ne!(en, zh);
        }
        for mode in ALL {
            let en = with_locale(Locale::En, || usage(mode));
            assert!(en.is_ascii() && en.len() > 40, "{en}");
        }
    }
}
