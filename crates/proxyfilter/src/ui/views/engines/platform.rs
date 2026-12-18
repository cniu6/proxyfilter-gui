//! Which modes this operating system offers, in the order the page lists them.
//!
//! The page shows only modes that can work on the running system. TUN comes
//! first because it covers every app without opening a port. Next come the
//! per-app redirects that need no injection and no virtual adapter; the local
//! port is an opt-in extra for apps with their own proxy setting or 1-click OS proxy.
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

/// Whether the page offers `mode` as a switchable engine on `os`. Each system
/// lists its own per-app redirects.
pub(super) fn offered(mode: EngineMode, os: HostOs) -> bool {
    match mode {
        EngineMode::MixedInbound => false,
        EngineMode::Tun | EngineMode::DirectNic => os != HostOs::Other,
        EngineMode::NftRedirect | EngineMode::EbpfRedirect => os == HostOs::Linux,
        EngineMode::PfRedirect | EngineMode::NetworkExtension => os == HostOs::MacOs,
        EngineMode::WinDivert | EngineMode::WfpFirewall | EngineMode::WfpCalloutRedirect => {
            os == HostOs::Windows
        }
    }
}

/// Recommended first, then the per-app redirects and other modes that open no
/// port, then the opt-in port mode. Modes that share a rank never appear on the same system.
pub(super) fn display_rank(mode: EngineMode) -> u8 {
    match mode {
        EngineMode::Tun => 0,
        EngineMode::WinDivert | EngineMode::NftRedirect | EngineMode::NetworkExtension => 1,
        EngineMode::WfpCalloutRedirect | EngineMode::EbpfRedirect | EngineMode::PfRedirect => 2,
        EngineMode::WfpFirewall => 3,
        EngineMode::DirectNic => 4,
        EngineMode::MixedInbound => 5,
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

/// When to pick a mode and what it needs, under the list's how-it-works text.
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
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::{with_locale, Locale};

    const ALL: [EngineMode; 10] = [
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
    fn each_system_lists_only_its_modes_with_tun_first() {
        use EngineMode::*;
        assert_eq!(
            listed(HostOs::Windows),
            [Tun, WinDivert, WfpCalloutRedirect, WfpFirewall, DirectNic,]
        );
        assert_eq!(
            listed(HostOs::Linux),
            [Tun, NftRedirect, EbpfRedirect, DirectNic]
        );
        assert_eq!(
            listed(HostOs::MacOs),
            [Tun, NetworkExtension, PfRedirect, DirectNic]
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
