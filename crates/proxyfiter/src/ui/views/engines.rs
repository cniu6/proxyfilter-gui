//! Stop and rebind require an explicit second step. Reserved engines are read-only.
use crate::ui::{
    components::{card, hint, section_header, stage_tag, subcard},
    fields::Field,
    mode_label, Confirm, ProxyFiterApp,
};
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex, v_flex, Sizable,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfiter_core::{EngineMode, ImplementationStage};
use proxyfiter_engine::EngineStatus;

/// Offer only operations supported by a registered data path.
pub(crate) fn render(app: &ProxyFiterApp, cx: &mut Context<ProxyFiterApp>) -> Div {
    let (active, granted) = {
        let cfg = app.core.config.read();
        (cfg.active_engine, cfg.manual_pac_enabled)
    };
    let needs_consent = active == EngineMode::SystemProxyPac && !granted;
    let list = app.descriptors.iter().enumerate().map(|(i, desc)| {
        let mode = desc.mode;
        subcard(cx)
            .child(
                v_flex()
                    .gap_1()
                    .min_w_0()
                    .flex_1()
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .flex_wrap()
                            .child(div().text_sm().child(desc.name))
                            .child(stage_tag(desc.stage, cx))
                            .when(active == mode, |row| row.child(hint("当前选择", cx))),
                    )
                    .child(hint(desc.capabilities.notes.clone(), cx)),
            )
            .when(
                desc.stage == ImplementationStage::Real && (active != mode || needs_consent),
                |row| {
                    row.child(
                        Button::new(("activate", i))
                            .small()
                            .outline()
                            .label(if mode == EngineMode::SystemProxyPac {
                                "启用手动 PAC"
                            } else {
                                "使用此引擎"
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if mode == EngineMode::SystemProxyPac {
                                    this.confirm = Some(Confirm::EnablePac);
                                } else {
                                    this.confirm = None;
                                    this.report(this.core.switch_engine(mode), "引擎已切换");
                                }
                                cx.notify();
                            })),
                    )
                },
            )
    });
    v_flex()
        .gap_2()
        .child(listener(app, !needs_consent, cx))
        .when(active == EngineMode::SystemProxyPac && granted, |page| {
            page.child(super::pac::render(app, cx))
        })
        .children(list)
}

fn listener(app: &ProxyFiterApp, allowed: bool, cx: &Context<ProxyFiterApp>) -> Div {
    let state = app.core.engine_status();
    let running = state == EngineStatus::Running;
    let (address, mode) = {
        let cfg = app.core.config.read();
        (cfg.mixed_listen_addr.clone(), cfg.active_engine)
    };
    let stage = app
        .descriptors
        .iter()
        .find(|d| d.mode == mode)
        .map(|d| d.stage);
    let active = allowed && stage == Some(ImplementationStage::Real);
    let status_button = Button::new("engine-control")
        .small()
        .outline()
        .label(if running {
            "停止监听"
        } else {
            "启动监听"
        })
        .on_click(cx.listener(move |this, _, _, cx| {
            if running {
                this.confirm = Some(Confirm::Stop);
            } else {
                this.report(this.core.start_engine(), "已启动监听");
            }
            cx.notify();
        }));
    card(cx)
        .child(section_header(
            format!("{} · {address}", mode_label(mode)),
            if allowed {
                "应用需手动接入 HTTP CONNECT 或 SOCKS5。仅接受回环地址，不修改系统代理。"
            } else {
                "尚未确认手动 PAC，请在下方启用，或切换回 Mixed。"
            },
            active.then(|| status_button.into_any_element()),
            cx,
        ))
        .child(
            h_flex()
                .items_end()
                .gap_2()
                .child(
                    app.listener
                        .render("回环地址与端口（支持 IPv4、IPv6 或 localhost）", cx),
                )
                .child(
                    Button::new("revert-listener")
                        .small()
                        .outline()
                        .label("放弃编辑")
                        .on_click(cx.listener(|this, _, window, cx| {
                            let addr = this.core.config.read().mixed_listen_addr.clone();
                            this.listener = Field::new(addr, "回环地址:端口", window, cx);
                            this.confirm = None;
                            this.message("已恢复当前监听地址");
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("check-listener")
                        .small()
                        .outline()
                        .label("检查变更")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.confirm = None;
                            let mut candidate = this.core.config.read().clone();
                            let next = this.listener.text(cx);
                            if candidate.mixed_listen_addr == next {
                                this.message("监听地址没有变化");
                            } else {
                                candidate.mixed_listen_addr.clone_from(&next);
                                match candidate.validate() {
                                    Ok(()) => {
                                        this.confirm = Some(Confirm::Rebind(next));
                                        this.message("地址格式有效，应用时将检查端口是否可用。");
                                    }
                                    Err(err) => this.error(err),
                                }
                            }
                            cx.notify();
                        })),
                ),
        )
        .when(
            matches!(
                app.confirm,
                Some(Confirm::Rebind(_) | Confirm::Stop | Confirm::EnablePac)
            ),
            |page| page.child(confirm(app, cx)),
        )
}

fn confirm(app: &ProxyFiterApp, cx: &Context<ProxyFiterApp>) -> Div {
    let request = app.confirm.clone();
    let warning = match &request {
        Some(Confirm::Rebind(next)) => format!("切换到 {next}，运行中的连接可能断开。"),
        Some(Confirm::EnablePac) => "允许监听时在当前回环端口提供 PAC 地址？请手动配置支持 SOCKS5 PAC 的客户端，不会更改系统代理。".into(),
        _ => "停止监听将断开当前连接。".into(),
    };
    h_flex()
        .gap_2()
        .items_center()
        .flex_wrap()
        .child(hint(warning, cx))
        .child(
            Button::new("cancel-engine")
                .small()
                .outline()
                .label("取消")
                .on_click(cx.listener(|this, _, _, cx| {
                    this.confirm = None;
                    cx.notify();
                })),
        )
        .child(
            Button::new("confirm-engine")
                .small()
                .danger()
                .label("确认执行")
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.confirm = None;
                    match &request {
                        Some(Confirm::EnablePac) => {
                            this.report(
                                this.core.switch_engine(EngineMode::SystemProxyPac),
                                "已允许手动 PAC，监听运行时可复制地址。",
                            );
                        }
                        Some(Confirm::Stop) => {
                            this.report(this.core.stop_engine(), "已停止监听");
                        }
                        Some(Confirm::Rebind(next)) if next == &this.listener.text(cx) => {
                            this.change_config("监听配置已保存", |cfg| {
                                cfg.mixed_listen_addr.clone_from(next)
                            });
                        }
                        _ => this.error("地址发生变化，请重新检查"),
                    }
                    cx.notify();
                })),
        )
}
