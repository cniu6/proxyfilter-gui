//! Advanced node settings, folded away: most nodes follow the global DNS.
use crate::i18n::nodes as tr;
use crate::ui::components::hint;
use crate::ui::node_draft::NodeDraft;
use crate::ui::widgets::control::ControlExt;
use crate::ui::ProxyFilterApp;
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex, v_flex, IconName,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

pub(super) fn render(draft: &NodeDraft, cx: &Context<ProxyFilterApp>) -> Div {
    let open = draft.advanced;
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
            view.child(draft.dns.render(tr::node_dns(), cx))
                .child(hint(tr::node_dns_hint(), cx))
        })
}
