//! Display follows typed registration metadata, never the engine's diagnostic strings.
use crate::i18n::engines as tr;
use proxyfilter_core::{EngineMode, ImplementationStage};
use proxyfilter_engine::EngineDescriptor;

pub(super) fn title(mode: EngineMode) -> &'static str {
    match mode {
        EngineMode::MixedInbound => tr::mixed_name(),
        EngineMode::WinDivert => tr::divert_name(),
        EngineMode::Tun => tr::tun_name(),
        EngineMode::WfpCalloutRedirect => tr::callout_name(),
        EngineMode::NftRedirect => tr::nft_name(),
        EngineMode::EbpfRedirect => tr::ebpf_name(),
        EngineMode::PfRedirect => tr::pf_name(),
        EngineMode::NetworkExtension => tr::ne_name(),
        EngineMode::WfpFirewall => tr::firewall_name(),
        EngineMode::ProcessHook => tr::inject_name(),
        EngineMode::NdisFilter => tr::ndis_name(),
        EngineMode::Gateway => tr::gateway_name(),
        EngineMode::DirectNic => tr::nic_name(),
    }
}

pub(super) fn description(desc: &EngineDescriptor) -> String {
    match desc.mode {
        EngineMode::MixedInbound => {
            let caps = &desc.capabilities;
            if desc.stage != ImplementationStage::Real || !caps.tcp || !caps.udp {
                return tr::unavailable().to_owned();
            }
            let mut parts = vec![tr::local_detail()];
            if caps.process_attribution {
                parts.push(tr::attribution());
            }
            parts.join(" ")
        }
        EngineMode::WinDivert => tr::divert_detail().to_owned(),
        EngineMode::ProcessHook if super::platform::HostOs::current().is_linux() => {
            tr::inject_linux_detail().to_owned()
        }
        EngineMode::ProcessHook => tr::inject_detail().to_owned(),
        EngineMode::NdisFilter => tr::ndis_detail().to_owned(),
        EngineMode::Gateway => tr::gateway_detail().to_owned(),
        EngineMode::Tun => tr::tun_detail().to_owned(),
        EngineMode::WfpCalloutRedirect => tr::callout_detail().to_owned(),
        EngineMode::NftRedirect => tr::nft_detail().to_owned(),
        EngineMode::EbpfRedirect => tr::ebpf_detail().to_owned(),
        EngineMode::PfRedirect => tr::pf_detail().to_owned(),
        EngineMode::NetworkExtension => tr::ne_detail().to_owned(),
        EngineMode::WfpFirewall => tr::firewall_detail().to_owned(),
        EngineMode::DirectNic => tr::nic_detail().to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::{description, title, EngineMode, ImplementationStage};
    use crate::i18n::{with_locale, Locale};
    use proxyfilter_engine::EngineRegistry;

    #[test]
    fn firewall_name_beside_the_switch_says_it_only_blocks() {
        use crate::i18n::engines as tr;
        with_locale(Locale::En, || {
            assert!(title(EngineMode::WfpFirewall).contains("block only, no proxy"));
            assert!(tr::stacked_hint().contains("never proxies"));
        });
        with_locale(Locale::Zh, || {
            assert!(title(EngineMode::WfpFirewall).contains("只拦截，不分流"));
            assert!(tr::stacked_hint().contains("只拦截，不分流"));
        });
    }

    #[test]
    fn engine_list_uses_localized_metadata_not_raw_diagnostics() {
        let engines = EngineRegistry::with_defaults().descriptors();
        assert_eq!(engines.len(), 13);
        for mut desc in engines {
            desc.name = "DO_NOT_DISPLAY";
            let render = || format!("{}: {}", title(desc.mode), description(&desc));
            let en = with_locale(Locale::En, render);
            let zh = with_locale(Locale::Zh, render);
            assert_ne!(en, zh);
            assert!(!en.contains("DO_NOT_DISPLAY") && !zh.contains("DO_NOT_DISPLAY"));
            assert!(en.is_ascii(), "{en}");
            if desc.mode == EngineMode::MixedInbound {
                assert!(en.contains("SOCKS5") && zh.contains("SOCKS5"));
                desc.stage = ImplementationStage::PreRegisteredStub;
                assert!(!with_locale(Locale::En, || description(&desc)).contains("SOCKS5"));
            }
        }
    }
}
