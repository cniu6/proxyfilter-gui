//! Manual PAC service and static script export are distinct, never system settings.
use crate::i18n::engines as tr;
use crate::problem::Problem;
use crate::ui::widgets::control::ControlExt;
use crate::ui::{Frame, ProxyFilterApp};
use gpui_kit::component::{button::Button, IconName};
use gpui_kit::*;
use proxyfilter_core::{
    pac::{local_pac, local_pac_url},
    EngineMode,
};
use proxyfilter_engine::EngineStatus;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Output {
    Script,
    Url,
}

fn available(mode: EngineMode, confirmed: bool, state: EngineStatus) -> Option<Output> {
    if state != EngineStatus::Running {
        return None;
    }
    match mode {
        EngineMode::MixedInbound => Some(Output::Script),
        EngineMode::SystemProxyPac if confirmed => Some(Output::Url),
        _ => None,
    }
}

fn current(app: &ProxyFilterApp) -> Option<Output> {
    let status = app.core.engine_status();
    let cfg = app.core.config.read();
    available(cfg.active_engine, cfg.manual_pac_enabled, status)
}

fn copy_button(
    frame: Frame,
    output: Output,
    label: &'static str,
    cx: &Context<ProxyFilterApp>,
) -> AnyElement {
    Button::new("copy-pac")
        .dense()
        .icon(IconName::Copy)
        .text_label(label)
        .on_click(cx.listener(move |this, _, _, cx| {
            if !this.allows(frame) {
                return;
            }
            if current(this) != Some(output) {
                this.problem(&anyhow::Error::new(Problem::new(tr::pac_stale, "PF4007")));
            } else {
                let addr = this.core.config.read().mixed_listen_addr.clone();
                let (result, success) = match output {
                    Output::Script => (local_pac(&addr), tr::copied_script()),
                    Output::Url => (local_pac_url(&addr), tr::copied_url()),
                };
                this.copy_text(result, success, cx);
            }
            cx.notify();
        }))
        .into_any_element()
}

/// What the PAC layer row adds while the listener runs: the URL line (only
/// in manual PAC mode, the opt-in HTTP endpoint) and one dense copy button.
/// Mixed mode offers the static script instead. Nothing while stopped.
pub(super) fn layer_extras(
    app: &ProxyFilterApp,
    cx: &Context<ProxyFilterApp>,
) -> (Option<String>, Option<AnyElement>) {
    match current(app) {
        Some(Output::Url) => match local_pac_url(&app.core.config.read().mixed_listen_addr) {
            Ok(url) => (
                Some(url),
                Some(copy_button(app.frame(), Output::Url, tr::copy_url(), cx)),
            ),
            Err(_) => (Some(tr::url_unavailable().to_owned()), None),
        },
        Some(Output::Script) => (
            None,
            Some(copy_button(
                app.frame(),
                Output::Script,
                tr::copy_script(),
                cx,
            )),
        ),
        None => (None, None),
    }
}

#[cfg(test)]
mod tests {
    use super::{available, local_pac, local_pac_url, tr, EngineMode, EngineStatus, Output};
    use crate::i18n::{with_locale, Locale};

    #[test]
    fn pac_instructions_change_language_but_the_script_and_url_do_not() {
        let render = || {
            let addr = "[::1]:43210";
            (
                tr::url_usage(),
                tr::script_usage(),
                local_pac(addr).unwrap(),
                local_pac_url(addr).unwrap(),
            )
        };
        let en = with_locale(Locale::En, render);
        let zh = with_locale(Locale::Zh, render);
        assert_ne!(en.0, zh.0);
        assert_ne!(en.1, zh.1);
        assert!(en.0.contains("SOCKS5 PAC") && zh.0.contains("SOCKS5 PAC"));
        assert_eq!(en.2, zh.2);
        assert_eq!(en.3, zh.3);
        assert_eq!(en.3, "http://[::1]:43210/proxy.pac");
    }

    #[test]
    fn clipboard_options_require_running_listener_and_explicit_consent() {
        use EngineMode::{MixedInbound, SystemProxyPac};
        use EngineStatus::{Running, Stopped, StubReady};
        assert_eq!(
            available(MixedInbound, false, Running),
            Some(Output::Script)
        );
        assert_eq!(available(MixedInbound, true, Stopped), None);
        assert_eq!(available(SystemProxyPac, false, Running), None);
        assert_eq!(available(SystemProxyPac, true, StubReady), None);
        assert_eq!(available(SystemProxyPac, true, Running), Some(Output::Url));
    }
}
