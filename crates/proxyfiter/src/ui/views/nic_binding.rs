//! Per-socket interface choices come only from current platform enumeration.
use crate::i18n::nodes as tr;
use crate::ui::{
    components::{card, hint, section_header, subcard_hover},
    palette, ProxyFiterApp,
};
use gpui_kit::component::{
    button::Button, h_flex, theme::ActiveTheme, v_flex, IconName, Sizable, StyledExt,
};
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
        let theme = cx.theme();
        let dot_color = if nic.is_up {
            theme.success
        } else {
            theme.muted_foreground
        };
        subcard_hover(cx)
            .when(app.compact, |row| row.flex_col().items_start())
            .child(
                v_flex()
                    .when(app.compact, |info| info.w_full())
                    .when(!app.compact, |info| info.flex_1())
                    .min_w_0()
                    .gap_1()
                    .child(
                        h_flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .text_sm()
                                    .font_medium()
                                    .child(nic.friendly_name.clone()),
                            )
                            .child(
                                h_flex()
                                    .items_center()
                                    .gap_1()
                                    .px_1p5()
                                    .py_0p5()
                                    .rounded(px(4.))
                                    .bg(palette::status_tint(dot_color, theme.is_dark()))
                                    .text_color(dot_color)
                                    .text_size(px(11.))
                                    .font_medium()
                                    .child(div().size(px(5.)).rounded_full().bg(dot_color))
                                    .child(state),
                            ),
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
