//! Per-socket interface choices come only from current platform enumeration.
use crate::i18n::nodes as tr;
use crate::ui::{
    components::{card, hint, section_header, subcard},
    ProxyFiterApp,
};
use gpui_kit::component::{button::Button, v_flex, IconName, Sizable};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfiter_core::RuleAction;

/// List active and inactive interfaces without simulating rates, process counts or routes.
pub(crate) fn render(app: &ProxyFiterApp, cx: &mut Context<ProxyFiterApp>) -> Div {
    let refresh = Button::new("refresh-nic")
        .small()
        .outline()
        .icon(IconName::RefreshCw)
        .label(tr::refresh_adapters())
        .on_click(cx.listener(|this, _, window, cx| {
            this.refresh_interfaces(window, cx);
            cx.notify();
        }));
    let retained = app.core.config.read().nic_bindings.len();
    let head = card(cx)
        .child(section_header(
            tr::adapter_title(),
            tr::adapter_hint(),
            Some(refresh.into_any_element()),
            cx,
        ))
        .child(hint(tr::adapter_scope(), cx))
        .when(retained > 0, |page| {
            page.child(hint(tr::legacy(retained), cx))
        })
        .when(app.interfaces.is_none(), |page| {
            page.child(hint(tr::adapter_privacy(), cx))
        });
    let adapters = app.adapters().iter().enumerate().map(|(i, nic)| {
        let id = nic.id.clone();
        let state = if nic.is_up {
            tr::online()
        } else {
            tr::unavailable()
        };
        let addresses = nic
            .ipv4
            .iter()
            .chain(nic.ipv6.iter())
            .cloned()
            .collect::<Vec<_>>()
            .join(" · ");
        subcard(cx)
            .when(app.compact, |row| row.flex_col().items_start())
            .child(
                v_flex()
                    .when(app.compact, |info| info.w_full())
                    .when(!app.compact, |info| info.flex_1())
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
                        .label(tr::new_direct_rule())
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
