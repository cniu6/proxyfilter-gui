//! ① 基本: name, enable switch and — for new rules only — the insertion
//! position. Editing keeps the stored position; saving never moves a rule.
use super::{chips::annotate, plan};
use crate::ui::{
    components::{hint, section_header, setting_switch_row},
    fields::choice,
    rule_draft::{PlaceChoice, RuleDraft, Slot},
    ProxyFiterApp,
};
use gpui_kit::component::{h_flex, v_flex, Disableable};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfiter_core::evaluation_order;

/// 1-based evaluation position and total for the saved rule being edited.
fn saved_position(app: &ProxyFiterApp, id: &str) -> Option<(usize, usize)> {
    let cfg = app.core.config.read();
    let order = evaluation_order(&cfg.rules);
    order
        .iter()
        .position(|&i| cfg.rules[i].id == id)
        .map(|pos| (pos + 1, cfg.rules.len()))
}

fn place_button(
    id: &'static str,
    label: &'static str,
    place: PlaceChoice,
    active: bool,
    enabled: bool,
    cx: &Context<ProxyFiterApp>,
) -> gpui_kit::component::button::Button {
    choice(id, label, active)
        .disabled(!enabled)
        .on_click(cx.listener(move |this, _, _, cx| {
            if let Some(draft) = &mut this.rule {
                draft.place = place.clone();
            }
            cx.notify();
        }))
}

pub(super) fn render(app: &ProxyFiterApp, draft: &RuleDraft, cx: &Context<ProxyFiterApp>) -> Div {
    let (title, subtitle) = plan::heading(plan::Section::Basic, draft.is_default);
    let mut body = v_flex()
        .gap_2()
        .child(annotate(
            draft.name.render("规则名称", cx),
            draft,
            Slot::Name,
            cx,
        ))
        .child(setting_switch_row(
            "rule-enabled-draft",
            "启用此规则",
            "关闭后规则保留在列表中但不参与匹配。",
            draft.enabled,
            cx.listener(|this, next: &bool, _, cx| {
                if let Some(d) = &mut this.rule {
                    d.enabled = *next;
                }
                cx.notify();
            }),
            cx,
        ));
    body = body.child(position_block(app, draft, cx));
    v_flex()
        .gap_2()
        .child(section_header(title, subtitle, None, cx))
        .child(body)
}

fn position_block(app: &ProxyFiterApp, draft: &RuleDraft, cx: &Context<ProxyFiterApp>) -> Div {
    let mut block = v_flex().gap_1();
    if draft.original_id().is_none() {
        // New rule: the user picks where it lands in the evaluation order.
        let has_selection = app.rule_screen.selected_id().is_some();
        let after_ok = plan::after_selected_enabled(has_selection);
        block = block.child(
            h_flex()
                .gap_2()
                .items_center()
                .flex_wrap()
                .child(hint("插入位置", cx))
                .child(place_button(
                    "place-top",
                    "置顶",
                    PlaceChoice::Top,
                    draft.place == PlaceChoice::Top,
                    true,
                    cx,
                ))
                .child(place_button(
                    "place-after",
                    "紧随选中",
                    PlaceChoice::AfterSelected,
                    draft.place == PlaceChoice::AfterSelected,
                    after_ok,
                    cx,
                ))
                .child(place_button(
                    "place-bottom",
                    "置底",
                    PlaceChoice::Bottom,
                    draft.place == PlaceChoice::Bottom,
                    true,
                    cx,
                ))
                .when(!after_ok, |row| {
                    row.child(hint("先在列表中选中一条规则", cx))
                }),
        );
    } else if matches!(draft.place, PlaceChoice::After(_)) {
        // A clone keeps its 「right after the source」 placement.
        block = block.child(hint("副本规则 · 保存后紧随原规则", cx));
    } else if let Some((position, total)) =
        draft.original_id().and_then(|id| saved_position(app, id))
    {
        block = block.child(
            h_flex()
                .gap_2()
                .items_center()
                .flex_wrap()
                .child(hint(format!("第 {position} / {total} 条"), cx))
                .child(hint("在列表中用上移/下移调整顺序，保存不改变位置。", cx)),
        );
    }
    block
}
