//! Per-socket interface choices come only from current platform enumeration.
use crate::ui::{
    components::{card, hint, section_header, subcard},
    ProxyFiterApp,
};
use gpui_kit::component::{button::Button, v_flex, IconName, Sizable};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfiter_core::RuleAction;
use proxyfiter_engine::nic::try_list_system_interfaces;

/// List active and inactive interfaces without simulating rates, process counts or routes.
pub(crate) fn render(app: &ProxyFiterApp, cx: &mut Context<ProxyFiterApp>) -> Div {
    let refresh = Button::new("refresh-nic")
        .small()
        .outline()
        .icon(IconName::RefreshCw)
        .label("刷新网卡")
        .on_click(cx.listener(|this, _, _, cx| {
            match try_list_system_interfaces() {
                Ok(list) => {
                    this.interfaces = list;
                    this.message("已更新本机网卡列表");
                }
                Err(err) => {
                    this.interfaces.clear();
                    this.error(err);
                }
            }
            cx.notify();
        }));
    let retained = app.core.config.read().nic_bindings.len();
    let head = card(cx)
        .child(section_header(
            "按连接指定出口",
            "仅 Windows。对接入 Mixed 的新连接生效；绑定失败会拒绝连接，不改系统路由。",
            Some(refresh.into_any_element()),
            cx,
        ))
        .child(hint(
            "网卡直连在分流规则中指定；上游代理的出口请在节点中设置。程序退出后连接不会保留。",
            cx,
        ))
        .when(retained > 0, |page| {
            page.child(hint(
                format!(
                    "保留了 {retained} 项旧版网卡偏好，未写入系统。请按当前网卡重新设置分流规则。"
                ),
                cx,
            ))
        })
        .when(app.interfaces.is_empty(), |page| {
            page.child(hint(
                "暂未读取到网络接口。点击刷新可检查平台支持和读取状态。",
                cx,
            ))
        });
    let adapters = app.interfaces.iter().enumerate().map(|(i, nic)| {
        let id = nic.id.clone();
        let state = if nic.is_up { "在线" } else { "不可用" };
        let addresses = nic
            .ipv4
            .iter()
            .chain(nic.ipv6.iter())
            .cloned()
            .collect::<Vec<_>>()
            .join(" · ");
        subcard(cx)
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_1()
                    .child(
                        div()
                            .text_sm()
                            .child(format!("{} · {state}", nic.friendly_name)),
                    )
                    .child(hint(id.clone(), cx))
                    .when(!addresses.is_empty(), |page| {
                        page.child(hint(addresses, cx))
                    }),
            )
            .when(nic.is_up, |row| {
                row.child(
                    Button::new(("route-nic", i))
                        .small()
                        .outline()
                        .label("新建直连规则")
                        .on_click(cx.listener(move |this, _, w, cx| {
                            this.begin_rule(
                                None,
                                String::new(),
                                RuleAction::DirectNic(id.clone()),
                                w,
                                cx,
                            )
                        })),
                )
            })
    });
    v_flex().gap_2().child(head).children(adapters)
}
