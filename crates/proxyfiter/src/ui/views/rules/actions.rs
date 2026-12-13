//! Action targets are read from the current profile; adapter metadata is opt-in.
use crate::i18n::rule_editor as tr;
use crate::ui::{
    components::hint,
    controls::{interface_toggle, pager, PAGE_SIZE},
    fields::choice,
    rule_draft::RuleDraft,
    ProxyFiterApp,
};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfiter_core::RuleAction;

pub(super) fn render(app: &ProxyFiterApp, draft: &RuleDraft, cx: &Context<ProxyFiterApp>) -> Div {
    let (count, nodes) = {
        let cfg = app.core.config.read();
        let count = cfg.proxies.len();
        let start = draft.targets_page.min(count.saturating_sub(1) / PAGE_SIZE) * PAGE_SIZE;
        let nodes = cfg
            .proxies
            .iter()
            .skip(start)
            .take(PAGE_SIZE)
            .map(|node| {
                (
                    tr::proxy_node(&node.name),
                    RuleAction::Proxy(node.id.clone()),
                )
            })
            .collect::<Vec<_>>();
        (count, nodes)
    };
    let targets = [
        (tr::blocked().to_owned(), RuleAction::Block),
        (tr::direct().to_owned(), RuleAction::Direct),
    ]
    .into_iter()
    .chain(nodes)
    .chain(app.adapters().iter().filter(|n| n.is_up).map(|n| {
        (
            tr::adapter(&n.friendly_name),
            RuleAction::DirectNic(n.id.clone()),
        )
    }));
    v_flex()
        .gap_2()
        .child(div().text_sm().child(format!(
            tr::action_current(
            match &draft.action {
                RuleAction::DirectNic(id) => app.interface_label(id, tr::direct()),
                other => super::model::action(other),
            }
        )))
        .child(
            h_flex()
                .gap_2()
                .flex_wrap()
                .child(interface_toggle(app, cx))
                .children(targets.enumerate().map(|(i, (label, action))| {
                    choice(("rule-target", i), label.clone(), action == draft.action)
                        .max_w(px(196.))
                        .tooltip(label)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(d) = &mut this.rule {
                                d.action.clone_from(&action);
                            }
                            cx.notify();
                        }))
                })),
        )
        .when(count == 0, |page| {
            page.child(hint(
                tr::no_upstreams(),
                cx,
            ))
        })
        .when(count > PAGE_SIZE, |page| {
            page.child(pager(
                "targets",
                count,
                draft.targets_page,
                |app, index| {
                    if let Some(d) = &mut app.rule {
                        d.targets_page = index;
                    }
                },
                cx,
            ))
        })
}
