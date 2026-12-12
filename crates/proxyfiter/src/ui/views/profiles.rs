//! Clipboard import has a review step. The reviewed object, not a second read,
//! is passed to the runtime only after the user confirms replacement.
use super::pac;
use crate::ui::{
    components::{card, hint, mono_box, section_header},
    fields::{choice, fresh_id, Field},
    ProxyFiterApp,
};
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex, v_flex, IconName, Sizable,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfiter_core::{
    exchange::import_routing_into, export_config_string, export_config_to_dir, AppConfig,
    EngineMode, ExportFormat, RuleAction,
};

/// Render only sanitized metadata; do not keep serialized exports in the app state.
pub(crate) fn render(app: &ProxyFiterApp, cx: &mut Context<ProxyFiterApp>) -> Div {
    let fmt = app.export_format;
    let formats = [
        (ExportFormat::Toml, "TOML"),
        (ExportFormat::Json, "JSON"),
        (ExportFormat::ProxifierPpx, "Proxifier PPX"),
        (ExportFormat::ClashYaml, "Clash YAML"),
    ];
    let external = matches!(fmt, ExportFormat::ProxifierPpx | ExportFormat::ClashYaml);
    let current = summary(&app.core.config.read());
    let settings = card(cx)
        .child(section_header(
            "当前配置",
            "TOML 与 JSON 包含完整配置。PPX 和 Clash / Mihomo YAML 仅支持可等价转换的路由子集。",
            None,
            cx,
        ))
        .child(mono_box(current, "", cx))
        .child(
            h_flex()
                .gap_2()
                .flex_wrap()
                .children(formats.into_iter().enumerate().map(|(i, (f, label))| {
                    choice(("format", i), label, fmt == f).on_click(cx.listener(
                        move |this, _, _, cx| {
                            this.export_format = f;
                            this.pending_import = None;
                            this.message(format!("已选择 {}", f.label()));
                            cx.notify();
                        },
                    ))
                })),
        );
    let preview = Button::new("import-preview")
        .small()
        .outline()
        .label("读取剪贴板并预览")
        .on_click(cx.listener(|this, _, _, cx| {
            this.preview_import(cx);
            cx.notify();
        }));
    let import = card(cx)
        .child(section_header(
            "导入配置",
            "请先复制所选格式的配置文本。预览不会更改运行中的设置。",
            Some(preview.into_any_element()),
            cx,
        ))
        .when_some(app.pending_import.as_ref(), |page, candidate| {
            page.child(mono_box(summary(candidate), "", cx))
                .child(hint(
                    if external {
                        "只替换节点、规则与默认动作，保留本机监听和防护等设置。"
                    } else {
                        "确认后将替换当前配置。更换监听地址会中断现有连接。"
                    },
                    cx,
                ))
                .child(
                    h_flex()
                        .gap_2()
                        .child(
                            Button::new("confirm-import")
                                .small()
                                .danger()
                                .label(if external {
                                    "确认替换路由"
                                } else if candidate.active_engine == EngineMode::SystemProxyPac
                                    && candidate.manual_pac_enabled
                                {
                                    "确认导入并允许本机 PAC"
                                } else {
                                    "确认替换配置"
                                })
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.confirm_import(window, cx);
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new("cancel-import")
                                .small()
                                .outline()
                                .label("取消导入")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.pending_import = None;
                                    this.message("已取消导入，当前配置未改变。");
                                    cx.notify();
                                })),
                        ),
                )
        });
    let export = card(cx)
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
        );
    v_flex()
        .gap_3()
        .child(settings)
        .child(import)
        .child(export)
        .child(pac::render(app, cx))
}

fn summary(cfg: &AppConfig) -> Vec<String> {
    let default = match &cfg.default_action {
        RuleAction::Direct => "直连",
        RuleAction::Block => "阻断",
        RuleAction::Proxy(_) => "指定代理",
        RuleAction::DirectNic(_) => "指定网卡",
        RuleAction::AdaptiveGroup {
            fallback_direct: true,
            ..
        } => "自适应代理，允许回退直连",
        RuleAction::AdaptiveGroup { .. } => "自适应代理，不回退直连",
    };
    vec![
        cfg.profile_summary(),
        format!("监听：{} · 默认动作：{default}", cfg.mixed_listen_addr),
    ]
}

impl ProxyFiterApp {
    fn preview_import(&mut self, cx: &mut App) {
        self.pending_import = None;
        if self.node.is_some()
            || self.rule.is_some()
            || self.listener.text(cx) != self.core.config.read().mixed_listen_addr
        {
            return self.error("请先保存或放弃未完成的规则、节点或监听地址编辑");
        }
        let Some(raw) = cx
            .read_from_clipboard()
            .and_then(|entry| entry.text())
            .filter(|s| !s.trim().is_empty())
        else {
            return self.error("剪贴板中没有配置文本");
        };
        let parsed = import_routing_into(&self.core.config.read(), &raw, self.export_format);
        match parsed {
            Ok(candidate) => {
                self.pending_import = Some(candidate);
                self.message("配置已解析。请核对下方摘要，确认后才会应用。");
            }
            Err(err) => self.error(err),
        }
    }

    fn confirm_import(&mut self, window: &mut Window, cx: &mut App) {
        let Some(candidate) = self.pending_import.clone() else {
            return;
        };
        let addr = candidate.mixed_listen_addr.clone();
        if self.apply(candidate, "已导入预览中的配置") {
            self.listener = Field::new(addr, "回环地址:端口", window, cx);
            self.rule_page = 0;
            self.node_page = 0;
        }
    }

    pub(super) fn copy_text(
        &mut self,
        result: anyhow::Result<String>,
        success: &'static str,
        cx: &mut App,
    ) {
        match result {
            Ok(text) => {
                cx.write_to_clipboard(ClipboardItem::new_string(text));
                self.message(success);
            }
            Err(err) => self.error(err),
        }
    }
}
