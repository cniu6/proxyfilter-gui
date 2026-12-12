//! Manual PAC copy only. Never register an OS proxy or start a web server.
use crate::ui::{
    components::{card, section_header},
    ProxyFiterApp,
};
use gpui_kit::component::{button::Button, IconName, Sizable};
use gpui_kit::*;
use proxyfiter_core::{pac::local_pac, EngineMode};
use proxyfiter_engine::EngineStatus;

fn running(app: &ProxyFiterApp) -> bool {
    let mode = app.core.config.read().active_engine;
    mode == EngineMode::MixedInbound && app.core.engine_status() == EngineStatus::Running
}

pub(super) fn render(app: &ProxyFiterApp, cx: &Context<ProxyFiterApp>) -> Div {
    let button = running(app).then(|| {
        Button::new("copy-pac")
            .small()
            .outline()
            .icon(IconName::Copy)
            .label("复制本机 PAC")
            .on_click(cx.listener(|this, _, _, cx| {
                if running(this) {
                    let result = local_pac(&this.core.config.read().mixed_listen_addr);
                    this.copy_text(result, "已复制 PAC 脚本。请在兼容的客户端中手动使用。", cx);
                } else {
                    this.error("请先启动 Mixed 监听");
                }
                cx.notify();
            }))
            .into_any_element()
    });
    card(cx).child(section_header(
        "本机 PAC 脚本",
        "仅 Mixed 运行时可复制，需客户端支持 SOCKS5 PAC。不会修改系统设置，改端口后需重新复制。",
        button,
        cx,
    ))
}
