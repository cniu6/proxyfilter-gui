//! 「导入配置」 card: the clipboard preview stays review-only — the pending
//! candidate is applied (or stored as a profile) only after an explicit
//! confirm, and never re-reads the clipboard.
use super::model::{self, DiffBase};
use super::summary;
use crate::ui::views::profiles::ops;
use crate::ui::{
    components::{card, hint, mono_box, section_header},
    ProxyFiterApp,
};
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex,
    theme::ActiveTheme,
    v_flex, Sizable,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfiter_core::{exchange::import_routing_into, AppConfig, EngineMode, ExportFormat};

pub(super) fn render(app: &ProxyFiterApp, cx: &Context<ProxyFiterApp>) -> Div {
    let fmt = app.export_format;
    let external = matches!(fmt, ExportFormat::ProxifierPpx | ExportFormat::ClashYaml);
    let preview = Button::new("import-preview")
        .small()
        .outline()
        .label("读取剪贴板并预览")
        .on_click(cx.listener(|this, _, window, cx| {
            this.preview_import(window, cx);
            cx.notify();
        }));
    let mut card = card(cx).child(section_header(
        "导入配置",
        "请先复制所选格式的配置文本。预览不会更改运行中的设置。",
        Some(preview.into_any_element()),
        cx,
    ));
    card = card.when_some(app.pending_import.as_ref(), |page, candidate| {
        let base = DiffBase::of(&app.core.config.read());
        let lines = model::import_diff(&base, candidate, !external);
        page.child(mono_box(summary(candidate), "", cx))
            .children(lines.into_iter().map(|line| {
                hint(line.text, cx).text_color(if line.warn {
                    cx.theme().danger
                } else {
                    cx.theme().muted_foreground
                })
            }))
            .child(hint(
                if external {
                    "只替换节点、规则与默认动作，保留本机监听和防护等设置。"
                } else {
                    "确认后将替换当前配置。更换监听地址会中断现有连接。"
                },
                cx,
            ))
            .when(!external, |page| {
                page.child(hint(
                    "「导入为新档案」只保存节点、规则与默认动作；本机监听与防护等设置不会导入。",
                    cx,
                ))
            })
            .child(
                v_flex().gap_1().child(
                    h_flex()
                        .items_center()
                        .gap_2()
                        .child(
                            v_flex().flex_1().min_w(px(200.)).child(
                                app.import_name
                                    .render("档案名称（仅「导入为新档案」使用）", cx),
                            ),
                        )
                        .child(import_as_button(cx))
                        .child(replace_button(candidate, external, cx))
                        .child(cancel_button(cx)),
                ),
            )
    });
    card
}

fn import_as_button(cx: &Context<ProxyFiterApp>) -> Button {
    Button::new("import-as-profile")
        .small()
        .primary()
        .label("导入为新档案")
        .tooltip("只保存为新档案，不改变当前运行配置")
        .on_click(cx.listener(|this, _, _, cx| {
            let Some(candidate) = this.pending_import.clone() else {
                cx.notify();
                return;
            };
            let name = this.import_name.text(cx);
            let (taken, total) = this
                .profiles_cache
                .list()
                .map(|list| model::taken_names(list, None))
                .unwrap_or_default();
            if let Some(issue) = model::name_issue(&name, &taken, total, true) {
                this.error(model::name_issue_text(issue));
            } else {
                let profile = candidate.routing_profile(&name);
                match ops::import_named(this, &name, profile, cx) {
                    Ok(()) => this.message(format!(
                        "已导入为新档案「{name}」，可在上方「配置档案」中切换"
                    )),
                    Err(err) => this.error(err),
                }
            }
            cx.notify();
        }))
}

fn replace_button(candidate: &AppConfig, external: bool, cx: &Context<ProxyFiterApp>) -> Button {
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
        }))
}

fn cancel_button(cx: &Context<ProxyFiterApp>) -> Button {
    Button::new("cancel-import")
        .small()
        .outline()
        .label("取消导入")
        .on_click(cx.listener(|this, _, _, cx| {
            this.pending_import = None;
            this.message("已取消导入，当前配置未改变。");
            cx.notify();
        }))
}

impl ProxyFiterApp {
    fn preview_import(&mut self, window: &mut Window, cx: &mut App) {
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
                let stamp = chrono::Local::now().format("%Y-%m-%d %H:%M");
                self.import_name.entity().update(cx, |state, cx| {
                    state.set_value(format!("导入 {stamp}"), window, cx);
                });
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
            self.listener = crate::ui::fields::Field::new(addr, "回环地址:端口", window, cx);
            self.rule_page = 0;
            self.node_page = 0;
        }
    }
}
