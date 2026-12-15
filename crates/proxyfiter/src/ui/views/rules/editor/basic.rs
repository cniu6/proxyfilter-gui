//! ① 基本: name, enable switch and — for new rules only — the insertion
//! position. Editing keeps the stored position; saving never moves a rule.
use super::{chips::annotate, plan};
use crate::i18n::rules::editor as tr;
use crate::ui::{
    components::{hint, section_header, setting_switch_row},
    fields::choice,
    rule_draft::{PlaceChoice, RuleDraft, Slot},
    ProxyFiterApp,
};
use gpui_kit::component::{
    button::{Button, ButtonVariants, Toggle},
    h_flex,
    input::Input,
    theme::ActiveTheme,
    v_flex, Disableable, IconName, Sizable,
};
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
) -> Toggle {
    choice(id, label, active, cx)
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
            draft.name.render(tr::rule_name(), cx),
            draft,
            Slot::Name,
            cx,
        ))
        .child(setting_switch_row(
            "rule-enabled-draft",
            tr::enabled_switch(),
            tr::disabled_hint(),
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
    if !draft.is_default {
        body = body.child(priority_block(app, draft, cx));
    }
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
                .child(hint(tr::insert_position(), cx))
                .child(place_button(
                    "place-top",
                    tr::top(),
                    PlaceChoice::Top,
                    draft.place == PlaceChoice::Top,
                    true,
                    cx,
                ))
                .child(place_button(
                    "place-after",
                    tr::after_selected(),
                    PlaceChoice::AfterSelected,
                    draft.place == PlaceChoice::AfterSelected,
                    after_ok,
                    cx,
                ))
                .child(place_button(
                    "place-bottom",
                    tr::bottom(),
                    PlaceChoice::Bottom,
                    draft.place == PlaceChoice::Bottom,
                    true,
                    cx,
                ))
                .when(!after_ok, |row| row.child(hint(tr::select_first(), cx))),
        );
    } else if matches!(draft.place, PlaceChoice::After(_)) {
        // A clone keeps its 「right after the source」 placement.
        block = block.child(hint(tr::clone_hint(), cx));
    } else if let Some((position, total)) =
        draft.original_id().and_then(|id| saved_position(app, id))
    {
        block = block.child(
            h_flex()
                .gap_2()
                .items_center()
                .flex_wrap()
                .child(hint(tr::position_summary(position, total), cx))
                .child(hint(tr::move_hint(), cx)),
        );
    }
    block
}

fn priority_preset(
    id: &'static str,
    label: &'static str,
    value: &'static str,
    active: bool,
    cx: &Context<ProxyFiterApp>,
) -> Button {
    let mut btn = Button::new(id).xsmall();
    if active {
        btn = btn.primary();
    } else {
        btn = btn.outline();
    }
    btn.label(label)
        .on_click(cx.listener(move |this, _, window, cx| {
            if let Some(d) = &mut this.rule {
                d.priority.set_text(value, window, cx);
                d.priority_custom = true;
                d.issue = None;
            }
            cx.notify();
        }))
}

fn priority_block(app: &ProxyFiterApp, draft: &RuleDraft, cx: &Context<ProxyFiterApp>) -> Div {
    let current_val = draft.priority.text(cx);
    let presets = h_flex()
        .gap_1()
        .items_center()
        .flex_wrap()
        .child(priority_preset(
            "prio-high",
            tr::priority_high(),
            "100",
            current_val == "100",
            cx,
        ))
        .child(priority_preset(
            "prio-normal",
            tr::priority_normal(),
            "0",
            current_val == "0",
            cx,
        ))
        .child(priority_preset(
            "prio-low",
            tr::priority_low(),
            "-100",
            current_val == "-100",
            cx,
        ));
    let mut block = v_flex().gap_1().child(annotate(
        v_flex()
            .gap_1()
            .child(hint(tr::priority_label(), cx))
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .flex_wrap()
                    .child(
                        div().w(px(160.)).child(
                            Input::new(&draft.priority.entity())
                                .small()
                                .aria_label(tr::priority_label()),
                        ),
                    )
                    .child(presets),
            ),
        draft,
        Slot::Priority,
        cx,
    ));
    let shadowed = {
        let cfg = app.core.config.read();
        draft.preview_shadowed_by(&cfg.rules, app.rule_screen.selected_id(), cx)
    };
    if let Some(pos) = shadowed {
        block = block.child(
            h_flex()
                .items_center()
                .gap_1p5()
                .p_2()
                .rounded(px(6.))
                .border_1()
                .border_color(cx.theme().warning.opacity(0.6))
                .bg(cx.theme().warning.opacity(0.08))
                .child(IconName::CircleAlert)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_xs()
                        .text_color(cx.theme().warning)
                        .child(tr::shadow_warning(pos)),
                ),
        );
    }
    block
}
