//! The editor never replaces another draft. Leaving for the saved list is reversible.
use super::{actions, model::Page};
use crate::i18n::rule_editor as tr;
use crate::ui::{
    components::{card, hint},
    fields::{choice, Field},
    rule_draft::{RuleDraft, Slot},
    Confirm, ProxyFiterApp,
};
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex,
    theme::ActiveTheme,
    v_flex, IconName, Sizable, StyledExt,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfiter_core::TransportProtocol;

pub(super) fn render(
    app: &ProxyFiterApp,
    draft: &RuleDraft,
    page: &Page,
    cx: &Context<ProxyFiterApp>,
) -> Div {
    let title = if draft.is_default {
        tr::default_title()
    } else if draft.original_id().is_some() {
        tr::edit_title()
    } else {
        tr::new_title()
    };
    let controls = h_flex()
        .items_center()
        .gap_2()
        .flex_wrap()
        .child(
            Button::new("pause-rule")
                .small()
                .outline()
                .icon(IconName::ArrowLeft)
                .label(tr::back_list())
                .tooltip(tr::keep_draft())
                .on_click(cx.listener(|this, _, _, cx| {
                    this.show_rule_editor(false);
                    cx.notify();
                })),
        )
        .child(
            Button::new("cancel-rule")
                .small()
                .ghost()
                .label(tr::discard())
                .on_click(cx.listener(|this, _, _, cx| {
                    this.confirm = Some(Confirm::DiscardRule);
                    cx.notify();
                })),
        )
        .child(
            Button::new("save-rule")
                .small()
                .primary()
                .label(tr::save_apply())
                .on_click(cx.listener(|this, _, _, cx| {
                    this.confirm = None;
                    this.save_rule(cx);
                    cx.notify();
                })),
        );
    let header = h_flex()
        .items_center()
        .justify_between()
        .flex_wrap()
        .gap_2()
        .child(div().font_semibold().child(title))
        .child(controls);
    annotate(card(cx).child(header), draft, Slot::Save, cx)
        .when(app.compact, |panel| {
            panel.child(hint(
                format!(
                    "{} · 返回列表保留草稿",
                    page.summary(app.rule_filter, draft.original_id())
                ),
                cx,
            ))
        })
        .when(app.confirm == Some(Confirm::DiscardRule), |panel| {
            panel.child(confirm_discard(cx))
        })
        .when(!draft.is_default, |panel| {
            panel.child(conditions(draft, cx))
        })
        .when(draft.is_default, |panel| {
            panel.child(hint(tr::default_hint(), cx))
        })
        .child(
            v_flex()
                .border_t_1()
                .border_color(cx.theme().border)
                .pt_3()
                .gap_2()
                .child(div().font_semibold().child(tr::forwarding()))
                .child(annotate(
                    actions::render(app, draft, cx),
                    draft,
                    Slot::Action,
                    cx,
                )),
        )
}

fn confirm_discard(cx: &Context<ProxyFiterApp>) -> Div {
    h_flex()
        .gap_2()
        .items_center()
        .flex_wrap()
        .child(hint(tr::discard_warning(), cx))
        .child(
            Button::new("keep-rule")
                .small()
                .outline()
                .label(tr::continue_edit())
                .on_click(cx.listener(|this, _, _, cx| {
                    this.confirm = None;
                    cx.notify();
                })),
        )
        .child(
            Button::new("discard-rule")
                .small()
                .danger()
                .label(tr::confirm_discard())
                .on_click(cx.listener(|this, _, _, cx| {
                    if this.confirm == Some(Confirm::DiscardRule) {
                        this.close_rule_editor();
                        this.message(tr::discarded());
                        cx.notify();
                    }
                })),
        )
}

fn annotate(panel: Div, draft: &RuleDraft, slot: Slot, cx: &App) -> Div {
    panel.when_some(draft.issue_at(slot), |panel, reason| {
        panel.child(hint(tr::last_save(reason), cx).text_color(cx.theme().danger))
    })
}

fn conditions(draft: &RuleDraft, cx: &Context<ProxyFiterApp>) -> Div {
    let input = |slot, field: &Field, label| annotate(field.render(label, cx), draft, slot, cx);
    let protocols = [
        TransportProtocol::Any,
        TransportProtocol::Tcp,
        TransportProtocol::Udp,
    ];
    v_flex()
        .gap_2()
        .child(
            h_flex()
                .gap_2()
                .items_start()
                .child(input(Slot::Name, &draft.name, tr::name_placeholder()))
                .child(input(Slot::Priority, &draft.priority, tr::priority())), 
        )
        .child(annotate(
            div().font_semibold().pt_1().child(tr::conditions()),
            draft,
            Slot::Conditions,
            cx,
        ))
        .child(hint(tr::selector_hint(), cx))
        .child(
            h_flex()
                .gap_2()
                .items_start()
                .child(input(Slot::Processes, &draft.processes, tr::processes()))
                .child(input(Slot::Domains, &draft.domains, tr::domains())), 
        )
        .child(
            h_flex()
                .gap_2()
                .items_start()
                .child(input(Slot::Cidrs, &draft.cidrs, tr::cidrs()))
                .child(input(Slot::Ports, &draft.ports, tr::ports())), 
        )
        .child(
            h_flex()
                .gap_2()
                .items_center()
                .flex_wrap()
                .child(hint(tr::protocol(), cx))
                .children(protocols.into_iter().enumerate().map(|(i, p)| {
                    choice(("edit-proto", i), p.label(), draft.protocol == p).on_click(cx.listener(
                        move |this, _, _, cx| {
                            if let Some(d) = &mut this.rule {
                                d.protocol = p;
                            }
                            cx.notify();
                        },
                    ))
                }))
                .when(!protocols.contains(&draft.protocol), |row| {
                    row.child(hint(tr::preserve_protocol(draft.protocol.label()), cx))
                }),
        )
        .child(hint(tr::metadata_hint(), cx))
}
