//! One icon per routing mode, drawn for this app, so a mode is told apart at a
//! glance wherever it is named: the quick switch, the engine page and the
//! status bar.
use gpui_kit::component::Icon;
use proxyfilter_core::EngineMode;

macro_rules! icons {
    ($($name:ident = $file:literal),+ $(,)?) => {
        $(const $name: (&str, &[u8]) = (
            concat!("proxyfilter/modes/", $file),
            include_bytes!(concat!("../../resources/icons/modes/", $file)),
        );)+
        const ALL: &[(&str, &[u8])] = &[$($name),+];
    };
}

icons!(
    TUN = "tun.svg",
    DIVERT = "divert.svg",
    FIREWALL = "firewall.svg",
    CALLOUT = "callout.svg",
    NDIS = "ndis.svg",
    INJECT = "inject.svg",
    NIC = "nic.svg",
    NFT = "nft.svg",
    EBPF = "ebpf.svg",
    PF = "pf.svg",
    EXTENSION = "extension.svg",
    GATEWAY = "gateway.svg",
    PORT = "port.svg",
);

fn asset(mode: EngineMode) -> (&'static str, &'static [u8]) {
    match mode {
        EngineMode::Tun => TUN,
        EngineMode::WinDivert => DIVERT,
        EngineMode::WfpFirewall => FIREWALL,
        EngineMode::WfpCalloutRedirect => CALLOUT,
        EngineMode::NdisFilter => NDIS,
        EngineMode::ProcessHook => INJECT,
        EngineMode::DirectNic => NIC,
        EngineMode::NftRedirect => NFT,
        EngineMode::EbpfRedirect => EBPF,
        EngineMode::PfRedirect => PF,
        EngineMode::NetworkExtension => EXTENSION,
        EngineMode::Gateway => GATEWAY,
        EngineMode::MixedInbound => PORT,
    }
}

/// The icon of `mode`; size and colour are the caller's.
pub(crate) fn mode_icon(mode: EngineMode) -> Icon {
    Icon::default().path(asset(mode).0)
}

/// The bytes behind a mode icon's path, for the asset source.
pub(crate) fn load(path: &str) -> Option<&'static [u8]> {
    ALL.iter()
        .find(|(p, _)| *p == path)
        .map(|(_, bytes)| *bytes)
}

#[cfg(test)]
mod tests {
    use super::{asset, load, ALL};
    use proxyfilter_core::EngineMode::*;

    #[test]
    fn every_mode_has_its_own_icon() {
        let paths: std::collections::HashSet<_> = [
            MixedInbound,
            Tun,
            WinDivert,
            WfpFirewall,
            WfpCalloutRedirect,
            NdisFilter,
            ProcessHook,
            DirectNic,
            NftRedirect,
            EbpfRedirect,
            PfRedirect,
            NetworkExtension,
            Gateway,
        ]
        .into_iter()
        .map(|mode| asset(mode).0)
        .collect();
        assert_eq!(paths.len(), ALL.len());
        for path in paths {
            let svg = String::from_utf8_lossy(load(path).expect(path));
            assert!(
                svg.contains("<svg") && svg.contains("currentColor"),
                "{path}"
            );
        }
    }
}
