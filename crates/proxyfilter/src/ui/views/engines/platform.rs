//! Which modes this operating system offers, in the order the page lists them.
//!
//! The page shows only modes that can work on the running system, ordered by
//! how deep they reach into it. TUN stays the recommended one; the local port
//! is managed on the Proxy ports page.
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
        if crate::core::os_is("windows") {
            Self::Windows
        } else if crate::core::os_is("linux") {
            Self::Linux
        } else if crate::core::os_is("macos") {
            Self::MacOs
        } else {
            Self::Other
        }
    }

    pub(super) fn is_linux(self) -> bool {
        self == Self::Linux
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

/// Whether the page offers `mode` as a switchable engine on `os`. Each system
/// lists its own per-app redirects.
pub(super) fn offered(mode: EngineMode, os: HostOs) -> bool {
    match mode {
        EngineMode::MixedInbound => false,
        EngineMode::Tun | EngineMode::DirectNic => os != HostOs::Other,
        EngineMode::NftRedirect | EngineMode::EbpfRedirect | EngineMode::Gateway => {
            os == HostOs::Linux
        }
        EngineMode::PfRedirect | EngineMode::NetworkExtension => os == HostOs::MacOs,
        EngineMode::WinDivert
        | EngineMode::WfpFirewall
        | EngineMode::WfpCalloutRedirect
        | EngineMode::NdisFilter => os == HostOs::Windows,
        EngineMode::ProcessHook => matches!(os, HostOs::Windows | HostOs::Linux),
    }
}

/// How deep a mode reaches into the system, shallowest first: inside the
/// program, the routing table, the built-in packet filter, a virtual adapter,
/// then kernel hooks on connections, on packets and below the IP stack. Modes that share a rank never appear on the
/// same system.
pub(super) fn display_rank(mode: EngineMode) -> u8 {
    match mode {
        EngineMode::ProcessHook => 0,
        EngineMode::DirectNic => 1,
        EngineMode::WfpFirewall => 2,
        EngineMode::Tun => 3,
        EngineMode::WfpCalloutRedirect | EngineMode::NftRedirect | EngineMode::NetworkExtension => {
            4
        }
        EngineMode::WinDivert | EngineMode::EbpfRedirect | EngineMode::PfRedirect => 5,
        // Not deeper than the others, but listed last: it serves other devices.
        EngineMode::NdisFilter | EngineMode::Gateway => 6,
        EngineMode::MixedInbound => 7,
    }
}

pub(super) use crate::ui::opens_port;

pub(super) fn recommended(mode: EngineMode) -> bool {
    mode == DEFAULT_ENGINE
}

fn tun_usage(os: HostOs) -> &'static str {
    match os {
        HostOs::Linux => tr::tun_linux_use(),
        HostOs::MacOs => tr::tun_macos_use(),
        _ => tr::tun_use(),
    }
}

/// Injection is automatic on Windows and started by hand on Linux.
fn inject_usage(os: HostOs) -> &'static str {
    match os {
        HostOs::Linux => tr::inject_linux_use(),
        _ => tr::inject_use(),
    }
}

/// When to pick a mode and what it needs, under the guide's how-it-works text.
pub(super) fn usage(mode: EngineMode) -> &'static str {
    match mode {
        EngineMode::Tun => tun_usage(HostOs::current()),
        EngineMode::WinDivert => tr::divert_use(),
        EngineMode::WfpFirewall => tr::firewall_use(),
        EngineMode::WfpCalloutRedirect => tr::callout_use(),
        EngineMode::NftRedirect => tr::nft_use(),
        EngineMode::EbpfRedirect => tr::ebpf_use(),
        EngineMode::PfRedirect => tr::pf_use(),
        EngineMode::NetworkExtension => tr::ne_use(),
        EngineMode::DirectNic => tr::nic_use(),
        EngineMode::MixedInbound => tr::mixed_use(),
        EngineMode::ProcessHook => inject_usage(HostOs::current()),
        EngineMode::NdisFilter => tr::ndis_use(),
        EngineMode::Gateway => tr::gateway_use(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::{with_locale, Locale};

    const ALL: [EngineMode; 13] = [
        EngineMode::Gateway,
        EngineMode::ProcessHook,
        EngineMode::NdisFilter,
        EngineMode::NetworkExtension,
        EngineMode::PfRedirect,
        EngineMode::EbpfRedirect,
        EngineMode::NftRedirect,
        EngineMode::WfpCalloutRedirect,
        EngineMode::Tun,
        EngineMode::WinDivert,
        EngineMode::WfpFirewall,
        EngineMode::DirectNic,
        EngineMode::MixedInbound,
    ];

    fn listed(os: HostOs) -> Vec<EngineMode> {
        let mut modes: Vec<_> = ALL.into_iter().filter(|m| offered(*m, os)).collect();
        modes.sort_by_key(|m| display_rank(*m));
        modes
    }

    #[test]
    fn independent_ports_never_appear_in_the_capture_engine_selector() {
        for os in [HostOs::Windows, HostOs::Linux, HostOs::MacOs] {
            assert!(!offered(EngineMode::MixedInbound, os));
        }
    }

    #[test]
    fn each_system_lists_only_its_modes_deepest_last() {
        use EngineMode::*;
        assert_eq!(
            listed(HostOs::Windows),
            [
                ProcessHook,
                DirectNic,
                WfpFirewall,
                Tun,
                WfpCalloutRedirect,
                WinDivert,
                NdisFilter
            ]
        );
        assert_eq!(
            listed(HostOs::Linux),
            [
                ProcessHook,
                DirectNic,
                Tun,
                NftRedirect,
                EbpfRedirect,
                Gateway
            ]
        );
        assert_eq!(
            listed(HostOs::MacOs),
            [DirectNic, Tun, NetworkExtension, PfRedirect]
        );
        assert!(listed(HostOs::Other).is_empty());
        assert!(recommended(Tun) && !recommended(MixedInbound));
        assert!(!opens_port(Tun) && !opens_port(WinDivert) && !opens_port(WfpFirewall));
        for mode in [
            NftRedirect,
            EbpfRedirect,
            PfRedirect,
            NetworkExtension,
            WfpCalloutRedirect,
        ] {
            assert!(!opens_port(mode));
        }
        assert!(opens_port(MixedInbound));
    }

    #[test]
    fn tun_prerequisites_match_the_desktop() {
        for locale in [Locale::En, Locale::Zh] {
            with_locale(locale, || {
                let linux = tun_usage(HostOs::Linux);
                assert!(linux.contains("/dev/net/tun") && linux.contains("iproute2"));
                assert!(!linux.contains("wintun.dll"));
                let mac = tun_usage(HostOs::MacOs);
                assert!(mac.contains("utun") && !mac.contains("wintun.dll"));
                assert!(tun_usage(HostOs::Windows).contains("wintun.dll"));
            });
        }
    }

    #[test]
    fn every_mode_explains_when_to_use_it() {
        for mode in ALL {
            let en = with_locale(Locale::En, || usage(mode));
            assert!(en.is_ascii() && en.len() > 40, "{en}");
        }
    }
}
