//! Advanced node settings, folded away: most nodes follow the global DNS.
use crate::i18n::{common, nodes as tr};
use crate::ui::components::hint;
use crate::ui::node_draft::NodeDraft;
use crate::ui::widgets::control::ControlExt;
use crate::ui::widgets::suggest::{self, dns_suggestions, DnsKind};
use crate::ui::ProxyFilterApp;
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex, v_flex, IconName,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfilter_core::ProxyProtocol;
use std::rc::Rc;

pub(super) fn render(app: &ProxyFilterApp, draft: &NodeDraft, cx: &Context<ProxyFilterApp>) -> Div {
    let open = draft.advanced;
    let global_dns = Rc::new({
        let cfg = app.core.config.read();
        let server = &cfg.dns_and_leak.server;
        let mut all = server.doh_urls.clone();
        all.extend(server.upstreams.iter().cloned());
        all
    });
    let prefer_doh = matches!(draft.protocol, ProxyProtocol::Http | ProxyProtocol::Https);
    v_flex()
        .gap_1p5()
        .child(
            h_flex().child(
                Button::new("node-advanced")
                    .ghost()
                    .icon(if open {
                        IconName::ChevronDown
                    } else {
                        IconName::ChevronRight
                    })
                    .text_label(tr::advanced())
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(d) = &mut this.node {
                            d.advanced = !d.advanced;
                        }
                        cx.notify();
                    })),
            ),
        )
        .when(open, |view| {
            view.child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_1()
                    .child(hint(tr::node_dns(), cx))
                    .child(
                        suggest::SuggestInput::input(
                            &draft.dns.entity(),
                            tr::node_dns(),
                            move |query, typed| {
                                dns_suggestions(
                                    query,
                                    typed,
                                    DnsKind::Mixed { prefer_doh },
                                    &global_dns,
                                    Some(proxyfilter_core::MAX_NODE_DNS),
                                )
                            },
                        )
                        .existing_heading(common::suggest_global_dns())
                        .common_heading(common::suggest_common_dns())
                        .min_popup_width(px(300.)),
                    ),
            )
            .child(hint(tr::node_dns_hint(), cx))
        })
}
