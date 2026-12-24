//! ① 基本: name, enable switch and — for new rules only — the insertion
//! position. Editing keeps the stored position; saving never moves a rule.
use super::{chips::annotate, plan};
use crate::i18n::rules::editor as tr;
use crate::ui::tokens::CAPTION;
use crate::ui::widgets::control::ControlExt;
use crate::ui::widgets::prose::prose;
use crate::ui::{
    components::{hint, section_header, setting_switch_row},
    rule_draft::{PlaceChoice, RuleDraft, Slot},
    widgets::segmented::segmented,
    ProxyFilterApp,
};
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex,
    theme::ActiveTheme,
    v_flex, IconName,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfilter_core::{evaluation_order_with_default, OrderEntry};

/// 1-based evaluation position and total (including Default) for the saved rule being edited.
fn saved_position(app: &ProxyFilterApp, id: &str) -> Option<(usize, usize)> {
    let cfg = app.core.config.read();
    let order = evaluation_order_with_default(&cfg.rules, cfg.default_rule_priority);
    order
        .iter()
        .position(|entry| matches!(*entry, OrderEntry::Rule(i) if cfg.rules[i].id == id))
        .map(|pos| (pos + 1, order.len()))
}

pub(super) fn render(app: &ProxyFilterApp, draft: &RuleDraft, cx: &Context<ProxyFilterApp>) -> Div {
    let (title, subtitle) = plan::heading(plan::Section::Basic, draft.is_default);
    let existing_groups = {
        let cfg = app.core.config.read();
        super::super::filter::existing_groups(&cfg.rules)
    };
    let mut body = v_flex().gap_2().child(annotate(
        draft.name.render(tr::rule_name(), cx),
        draft,
        Slot::Name,
        cx,
    ));
    if !draft.is_default {
        let mut group_col = v_flex().flex_1().min_w(px(180.)).gap_1().child(annotate(
            draft.group.render(tr::group_label(), cx),
            draft,
            Slot::Group,
            cx,
        ));
        if !existing_groups.is_empty() {
            let current = draft.group.text(cx);
            let chips = existing_groups.into_iter().enumerate().fold(
                h_flex().gap_1().flex_wrap(),
                |row, (i, name)| {
                    let active = current == name;
                    let fill = name.clone();
                    let mut btn = Button::new(("rule-group-chip", i)).dense();
                    if active {
                        btn = btn.primary();
                    }
                    row.child(btn.text_label(name).on_click(cx.listener(
                        move |this, _, window, cx| {
                            if let Some(d) = &mut this.rule {
                                let next = if d.group.text(cx) == fill {
                                    ""
                                } else {
                                    fill.as_str()
                                };
                                d.group.set_text(next, window, cx);
                                d.issue = None;
                            }
                            cx.notify();
                        },
                    )))
                },
            );
            group_col = group_col.child(chips);
        }
        let tags_col = v_flex().flex_1().min_w(px(180.)).child(annotate(
            draft.tags.render(tr::tags_label(), cx),
            draft,
            Slot::Tags,
            cx,
        ));
        body = body.child(
            h_flex()
                .items_start()
                .gap_2()
                .flex_wrap()
                .child(group_col)
                .child(tags_col),
        );
    }
    body = body.child(setting_switch_row(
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

fn position_block(app: &ProxyFilterApp, draft: &RuleDraft, cx: &Context<ProxyFilterApp>) -> Div {
    let mut block = v_flex().gap_1();
    if draft.original_id().is_none() {
        // New rule: the user picks where it lands in the evaluation order.
        let has_selection = app.rule_screen.selected_id().is_some();
        let after_ok = plan::after_selected_enabled(has_selection);
        let mut options = vec![(PlaceChoice::Top, tr::top())];
        if after_ok {
            options.push((PlaceChoice::AfterSelected, tr::after_selected()));
        }
        options.push((PlaceChoice::Bottom, tr::bottom()));
        block = block.child(
            h_flex()
                .gap_2()
                .items_center()
                .flex_wrap()
                .child(hint(tr::insert_position(), cx))
                .child(segmented(
                    "rule-insert-place",
                    &options,
                    draft.place.clone(),
                    |this, place, _, _| {
                        if let Some(draft) = &mut this.rule {
                            draft.place = place;
                        }
                    },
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

/// What a priority preset does: an explicit weight, or "follow the chosen
/// placement" (new rules) / "keep the saved weight" (existing rules).
#[derive(Clone)]
enum Preset {
    Weight(String),
    Follow(String),
}

fn priority_preset(
    id: &'static str,
    label: &'static str,
    preset: Preset,
    active: bool,
    cx: &Context<ProxyFilterApp>,
) -> Button {
    let mut btn = Button::new(id);
    if active {
        btn = btn.primary();
    }
    btn.text_label(label)
        .on_click(cx.listener(move |this, _, window, cx| {
            if let Some(d) = &mut this.rule {
                match &preset {
                    Preset::Weight(value) => {
                        d.priority.set_text(value, window, cx);
                        d.priority_custom = true;
                        d.priority_follow = None;
                    }
                    Preset::Follow(value) => {
                        d.priority.set_text(value, window, cx);
                        d.priority_custom = false;
                        d.priority_follow = Some(value.clone());
                    }
                }
                d.issue = None;
            }
            cx.notify();
        }))
}

/// Weights for the presets, relative to the other rules: "high" lands above
/// every rule, "low" below every rule but never under an enabled Default
/// rule, which would leave it unreachable.
fn preset_weights(app: &ProxyFilterApp, draft: &RuleDraft) -> (i32, i32) {
    let cfg = app.core.config.read();
    let own = draft.original_id();
    let others = || {
        cfg.rules
            .iter()
            .filter(move |r| Some(r.id.as_str()) != own)
            .map(|r| r.priority)
    };
    let high = others().max().map_or(100, |top| top.saturating_add(100));
    let mut low = others()
        .min()
        .map_or(-100, |bottom| bottom.saturating_sub(100));
    if cfg.default_rule_enabled {
        if let Some(default) = cfg.default_rule_priority {
            // User rules win ties with the Default rule.
            low = low.max(default);
        }
    }
    (high, low)
}

fn priority_block(app: &ProxyFilterApp, draft: &RuleDraft, cx: &Context<ProxyFilterApp>) -> Div {
    let current_val = draft.priority.text(cx);
    let (high, low) = preset_weights(app, draft);
    let (high, low) = (high.to_string(), low.to_string());
    let follow = draft
        .original_priority()
        .map_or_else(|| "0".to_owned(), |p| p.to_string());
    let following =
        !draft.priority_custom || current_val == follow && draft.original_id().is_some();
    let presets = h_flex()
        .gap_1()
        .items_center()
        .flex_wrap()
        .child(priority_preset(
            "prio-high",
            tr::priority_high(),
            Preset::Weight(high.clone()),
            !following && current_val == high,
            cx,
        ))
        .child(priority_preset(
            "prio-normal",
            tr::priority_normal(),
            Preset::Follow(follow),
            following,
            cx,
        ))
        .child(priority_preset(
            "prio-low",
            tr::priority_low(),
            Preset::Weight(low.clone()),
            !following && current_val == low,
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
                    .child(div().w(px(160.)).child(crate::ui::widgets::control::input(
                        &draft.priority.entity(),
                        tr::priority_label(),
                    )))
                    .child(presets),
            ),
        draft,
        Slot::Priority,
        cx,
    ));
    let shadowed = {
        let cfg = app.core.config.read();
        draft.preview_shadowed_by(
            &cfg.rules,
            cfg.default_rule_enabled,
            cfg.default_rule_priority,
            app.rule_screen.selected_id(),
            cx,
        )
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
                        .text_size(CAPTION)
                        .text_color(cx.theme().warning)
                        .child(prose(tr::shadow_warning(pos))),
                ),
        );
    }
    block
}
