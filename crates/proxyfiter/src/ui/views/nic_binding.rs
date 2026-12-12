use crate::ui::ProxyFiterApp;
use crate::ui::components::{card, section_header, stage_tag, subcard};
use gpui_kit::component::{
    Sizable, StyledExt,
    button::{Button, ButtonVariants},
    h_flex,
    switch::Switch,
    tag::Tag,
    theme::ActiveTheme,
    v_flex,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfiter_core::ImplementationStage;

pub fn render(app: &ProxyFiterApp, cx: &mut Context<ProxyFiterApp>) -> impl IntoElement {
    let theme = cx.theme();
    let nic_bindings = app.core.config.read().nic_bindings.clone();

    let intro = card(cx).child(section_header(
        "指定物理网卡直连（设计目标：关闭软件不断链）",
        "枚举来自 Win32 GetAdaptersAddresses 真实读取；Kernel Route (CreateIpForwardEntry2) 与 IP_UNICAST_IF 写入逻辑已预留并在 Phase 3 实装",
        Some(
            h_flex()
                .gap_2()
                .child(Tag::success().small().child("REAL NIC ENUM"))
                .child(stage_tag(ImplementationStage::PreRegisteredStub))
                .into_any_element(),
        ),
        cx,
    ));

    let nic_section = v_flex()
        .gap_2()
        .child(section_header(
            format!("本机网络适配器列表 (共 {} 个)", app.interfaces.len()),
            "实时读取 LUID / IfIndex / IPv4 / 网关 / MAC / 链路速率",
            Some(
                Button::new("btn-refresh-nics")
                    .outline()
                    .small()
                    .label("刷新系统网卡")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.refresh_interfaces();
                        cx.notify();
                    }))
                    .into_any_element(),
            ),
            cx,
        ))
        .children(app.interfaces.iter().enumerate().map(|(idx, nic)| {
            let nic_id = nic.id.clone();
            let nic_name = nic.friendly_name.clone();
            let ip_str = if nic.ipv4.is_empty() {
                "无 IPv4".to_string()
            } else {
                nic.ipv4.join(", ")
            };
            subcard(cx)
                .child(
                    v_flex()
                        .gap_1()
                        .child(
                            h_flex()
                                .gap_2()
                                .items_center()
                                .child(
                                    div()
                                        .text_sm()
                                        .font_semibold()
                                        .text_color(theme.foreground)
                                        .child(nic.friendly_name.clone()),
                                )
                                .child(if nic.is_up {
                                    Tag::success().small().child("UP")
                                } else {
                                    Tag::secondary().small().child("DOWN")
                                })
                                .when(nic.is_physical, |this| {
                                    this.child(Tag::info().small().outline().child("物理网卡"))
                                }),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(format!(
                                    "IfIndex: {}  |  IP: {}  |  网关: {}  |  MAC: {}  |  速率: {} Mbps",
                                    nic.if_index,
                                    ip_str,
                                    nic.gateway.as_deref().unwrap_or("-"),
                                    nic.mac.as_deref().unwrap_or("-"),
                                    nic.speed_mbps
                                )),
                        ),
                )
                .child(
                    Button::new(("bind-nic-btn", idx))
                        .secondary()
                        .small()
                        .label("保存绑定策略")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.bind_sample_nic(&nic_id, &nic_name);
                            cx.notify();
                        })),
                )
        }));

    let policy_section = v_flex()
        .gap_2()
        .child(section_header(
            "已配置的进程网卡直连策略",
            "策略持久保存至 Schema v2，待 Phase 3 接入内核路由下发",
            None,
            cx,
        ))
        .children(nic_bindings.into_iter().enumerate().map(|(idx, p)| {
            let id = p.id.clone();
            subcard(cx)
                .child(
                    v_flex()
                        .gap_0p5()
                        .child(
                            h_flex()
                                .gap_2()
                                .items_center()
                                .child(
                                    div()
                                        .text_sm()
                                        .font_semibold()
                                        .text_color(theme.foreground)
                                        .child(p.process_pattern),
                                )
                                .child(Tag::warning().small().outline().child("不断链策略(预留)")),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(format!(
                                    "目标出口网卡: {} ({})",
                                    p.target_nic_name, p.target_nic_id
                                )),
                        ),
                )
                .child(
                    Switch::new(("nic-bind-sw", idx))
                        .checked(p.enabled)
                        .on_change(cx.listener(move |this, checked, _, cx| {
                            this.toggle_nic_binding(&id, *checked);
                            cx.notify();
                        })),
                )
        }));

    v_flex()
        .gap_4()
        .child(intro)
        .child(nic_section)
        .child(policy_section)
}
