//! Manual PAC service and static script export are distinct, never system settings.
use crate::ui::{
    components::{card, section_header},
    Frame, ProxyFiterApp,
};
use gpui_kit::component::{button::Button, IconName, Sizable};
use gpui_kit::*;
use proxyfiter_core::{
    pac::{local_pac, local_pac_url},
    EngineMode,
};
use proxyfiter_engine::EngineStatus;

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

fn current(app: &ProxyFiterApp) -> Option<Output> {
    let status = app.core.engine_status();
    let cfg = app.core.config.read();
    available(cfg.active_engine, cfg.manual_pac_enabled, status)
}

fn copy_button(
    frame: Frame,
    output: Output,
    label: &'static str,
    cx: &Context<ProxyFiterApp>,
) -> AnyElement {
    Button::new("copy-pac")
        .small()
        .outline()
        .icon(IconName::Copy)
        .label(label)
        .on_click(cx.listener(move |this, _, _, cx| {
            if !this.allows(frame) {
                return;
            }
            if current(this) != Some(output) {
                this.error("监听状态已变化，请先确认当前模式正在运行");
            } else {
                let addr = this.core.config.read().mixed_listen_addr.clone();
                let (result, success) = match output {
                    Output::Script => (
                        local_pac(&addr),
                        "已复制 PAC 脚本，请在兼容的客户端中使用。",
                    ),
                    Output::Url => (
                        local_pac_url(&addr),
                        "已复制本机 PAC 地址，未修改系统代理。",
                    ),
                };
                this.copy_text(result, success, cx);
            }
            cx.notify();
        }))
        .into_any_element()
}

/// Only advertise a URL when the opt-in local HTTP endpoint is running.
pub(super) fn render(app: &ProxyFiterApp, cx: &Context<ProxyFiterApp>) -> Div {
    let (title, detail, button) = match current(app) {
        Some(Output::Url) => {
            let url = local_pac_url(&app.core.config.read().mixed_listen_addr);
            match url {
                Ok(url) => (url, "请将此地址手动填入支持 SOCKS5 PAC 的本机客户端。切回 Mixed 或停止监听后，地址将不可用。",
                    Some(copy_button(app.frame(), Output::Url, "复制 PAC 地址", cx))),
                Err(_) => ("PAC 地址不可用".to_owned(), "请在监听引擎页检查回环地址和端口。", None),
            }
        }
        Some(Output::Script) => (
            "本机 PAC 脚本".to_owned(),
            "需客户端支持 SOCKS5 PAC。仅复制脚本，不提供 URL 或修改系统设置。改端口后请重新复制。",
            Some(copy_button(app.frame(), Output::Script, "复制本机 PAC", cx)),
        ),
        None => (
            "本机 PAC".to_owned(),
            "请先启动监听。Mixed 可复制静态脚本，手动 PAC 模式可复制本机 URL。",
            None,
        ),
    };
    card(cx).child(section_header(title, detail, button, cx))
}

#[cfg(test)]
mod tests {
    use super::{available, EngineMode, EngineStatus, Output};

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
