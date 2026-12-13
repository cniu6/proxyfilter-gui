//! 「当前配置」 card: sanitized summary (now including the active profile)
//! plus the shared export-format chips that also drive import preview.
use super::model;
use super::summary;
use super::FORMATS;
use crate::ui::{
    components::{card, mono_box, section_header},
    fields::choice,
    ProxyFiterApp,
};
use gpui_kit::component::h_flex;
use gpui_kit::*;

pub(super) fn render(app: &ProxyFiterApp, cx: &Context<ProxyFiterApp>) -> Div {
    let fmt = app.export_format;
    let mut lines = {
        let cfg = app.core.config.read();
        summary(&cfg)
    };
    lines.insert(
        1,
        format!(
            "活动档案：{}",
            model::active_label(app.profiles_cache.active(), app.profiles_cache.list())
        ),
    );
    card(cx)
        .child(section_header(
            "当前配置",
            "TOML 与 JSON 包含完整配置。PPX 和 Clash / Mihomo YAML 仅支持可等价转换的路由子集。",
            None,
            cx,
        ))
        .child(mono_box(lines, "", cx))
        .child(
            h_flex()
                .gap_2()
                .flex_wrap()
                .children(FORMATS.iter().enumerate().map(|(i, (f, label))| {
                    choice(("format", i), *label, fmt == *f).on_click(cx.listener(
                        move |this, _, _, cx| {
                            this.export_format = *f;
                            this.pending_import = None;
                            this.message(format!("已选择 {}", f.label()));
                            cx.notify();
                        },
                    ))
                })),
        )
}
