//! 「导出当前配置」 card: serialize the live configuration to `exports/`
//! or the clipboard. The format chips live on the 「当前配置」 card.
use crate::ui::{
    components::{card, section_header},
    fields::fresh_id,
    ProxyFiterApp,
};
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex, IconName, Sizable,
};
use gpui_kit::*;
use proxyfiter_core::{export_config_string, export_config_to_dir};

pub(super) fn render(app: &ProxyFiterApp, cx: &Context<ProxyFiterApp>) -> Div {
    let fmt = app.export_format;
    card(cx)
        .child(section_header(
            "导出当前配置",
            "导出包含节点地址和规则。请妥善保存，不要分享给不可信的接收方。",
            None,
            cx,
        ))
        .child(
            h_flex()
                .gap_2()
                .flex_wrap()
                .child(
                    Button::new("save-profile")
                        .primary()
                        .small()
                        .icon(IconName::FolderOpen)
                        .label(format!(
                            "导出 {} 文件",
                            fmt.extension().to_ascii_uppercase()
                        ))
                        .on_click(cx.listener(|this, _, _, cx| {
                            let target =
                                this.core.data_dir.join("exports").join(fresh_id("profile"));
                            let result = export_config_to_dir(
                                &this.core.config.read(),
                                target,
                                this.export_format,
                            );
                            match result {
                                Ok(path) => this.message(format!("已导出：{}", path.display())),
                                Err(err) => this.error(err),
                            }
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("copy-profile")
                        .small()
                        .outline()
                        .icon(IconName::Copy)
                        .label("复制当前配置")
                        .on_click(cx.listener(|this, _, _, cx| {
                            let result =
                                export_config_string(&this.core.config.read(), this.export_format);
                            this.copy_text(result, "已复制当前配置", cx);
                            cx.notify();
                        })),
                ),
        )
}
