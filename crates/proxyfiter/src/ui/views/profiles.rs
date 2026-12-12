use crate::ui::ProxyFiterApp;
use crate::ui::components::{card, mono_box, section_header};
use gpui_kit::component::{
    Sizable, StyledExt,
    button::{Button, ButtonVariants},
    h_flex,
    tag::Tag,
    theme::ActiveTheme,
    v_flex,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfiter_core::{AppConfig, ExportFormat};

pub fn render(app: &ProxyFiterApp, cx: &mut Context<ProxyFiterApp>) -> impl IntoElement {
    let theme = cx.theme();
    let preview_lines: Vec<String> = app
        .export_preview
        .lines()
        .take(42)
        .map(|s| s.to_string())
        .collect();

    let controls = card(cx)
        .child(section_header(
            "配置文件导出与跨软件互通导入中心",
            "支持 ProxyFiter 原生 TOML / JSON、Proxifier .ppx (实验导出/解析) 与 Clash/Mihomo YAML 规则导出",
            None::<AnyElement>,
            cx,
        ))
        .when_some(app.last_export_path.clone(), |this, path| {
            this.child(
                Tag::success()
                    .small()
                    .outline()
                    .child(format!("已写入磁盘: {}", path.display())),
            )
        })
        .child(h_flex().flex_wrap().gap_2().children(
            [
                ExportFormat::Toml,
                ExportFormat::Json,
                ExportFormat::ProxifierPpx,
                ExportFormat::ClashYaml,
            ]
            .into_iter()
            .enumerate()
            .map(|(idx, fmt)| {
                let active = app.export_format == fmt;
                let btn = Button::new(("exp-fmt", idx))
                    .small()
                    .label(fmt.label())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.export_format = fmt;
                        this.refresh_export_preview();
                        cx.notify();
                    }));
                if active { btn.primary() } else { btn.outline() }
            }),
        ))
        .child(
            h_flex()
                .flex_wrap()
                .gap_2()
                .child(
                    Button::new("btn-export-file")
                        .primary()
                        .small()
                        .label(format!("导出为 {}", app.export_format.default_filename()))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.export_to_disk();
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("btn-copy-export")
                        .secondary()
                        .small()
                        .label("复制当前配置到剪贴板")
                        .on_click(cx.listener(|this, _, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(
                                this.export_preview.clone(),
                            ));
                            this.status_banner = format!(
                                "已复制 {} 配置到系统剪贴板",
                                this.export_format.label()
                            )
                            .into();
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("btn-import-clipboard")
                        .outline()
                        .small()
                        .label("从剪贴板导入 (TOML/JSON/.ppx) 并 0.1s 生效")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.import_from_clipboard(cx);
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("btn-reset-default")
                        .danger()
                        .outline()
                        .small()
                        .label("恢复默认推荐配置")
                        .on_click(cx.listener(|this, _, _, cx| {
                            *this.core.config.write() = AppConfig::default();
                            this.hot_reload_now("已恢复默认推荐配置并重建索引");
                            cx.notify();
                        })),
                ),
        );

    let preview = card(cx)
        .child(
            div()
                .text_xs()
                .font_semibold()
                .text_color(theme.muted_foreground)
                .child(format!(
                    "实时预览（{} · 前 42 行）",
                    app.export_format.default_filename()
                )),
        )
        .child(mono_box(preview_lines, "无预览内容", cx));

    v_flex().gap_4().child(controls).child(preview)
}
