//! Text inputs of the DNS cards, kept apart from the main app struct.
use super::fields::Field;
use gpui_kit::*;
use proxyfilter_core::DnsServerConfig;

pub(super) struct FakeIpInputs {
    pub(super) pool: Field,
    pub(super) upstreams: Field,
    pub(super) port: Field,
    pub(super) doh: Field,
}

impl FakeIpInputs {
    pub(super) fn new(cfg: &DnsServerConfig, window: &mut Window, cx: &mut App) -> Self {
        Self {
            pool: Field::new_no_space(
                cfg.fake_ip_pool_v4.clone(),
                crate::i18n::fakeip::pool_placeholder,
                window,
                cx,
            ),
            upstreams: Field::new(
                cfg.upstreams.join(", "),
                crate::i18n::fakeip::upstreams_placeholder,
                window,
                cx,
            ),
            port: Field::new_port(
                cfg.listen_port.to_string(),
                crate::i18n::fakeip::listen_port_placeholder,
                window,
                cx,
            ),
            doh: Field::new(
                cfg.doh_urls.join(", "),
                crate::i18n::fakeip::doh_urls_placeholder,
                window,
                cx,
            ),
        }
    }

    pub(super) fn refresh(&self, window: &mut Window, cx: &mut App) {
        self.pool.refresh(window, cx);
        self.upstreams.refresh(window, cx);
        self.port.refresh(window, cx);
        self.doh.refresh(window, cx);
    }
}
