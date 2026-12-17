//! Batch action strip for the rules list: select all filtered / clear,
//! enable, disable, move as a group and a two-step delete confirmation.
//!
//! Every action works on the stable IDs in `BatchState` and submits exactly
//! one config transaction through the shared version-checked entry point.

use super::{filter, list, nav_state, rows::RuleRow};
use crate::i18n::rules as tr;
use crate::ui::widgets::control::ControlExt;
use crate::ui::{components::card, ProxyFilterApp};
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex,
    theme::ActiveTheme,
    v_flex, Disableable,
};
use gpui_kit::*;
use proxyfilter_core::Move;

/// Visible IDs in evaluation order, including the Default rule row.
pub(in crate::ui::views::rules) fn visible_ids(rows: &[RuleRow]) -> Vec<&str> {
    rows.iter().map(|row| row.id.as_str()).collect()
}

pub(in crate::ui) fn render(
    app: &ProxyFilterApp,
    rows: &[RuleRow],
    cx: &Context<ProxyFilterApp>,
) -> Div {
    let visible = visible_ids(rows);
    let state = &app.rule_batch;
    let ids = state.selected_ids();
    let count = ids.len();
    let has_selection = count > 0;
    let pending = state.pending_delete().map(<[String]>::to_vec);
    let is_default_only = ids.len() == 1 && ids[0] == nav_state::DEFAULT_RULE_ID;
    let search = app.rule_screen.search.text(cx);
    let reorder_ok = filter::reorder_enabled(app.rule_filter, app.rule_screen.proto, &search);

    let select_all = Button::new("rule-batch-select-all")
        .text_label(tr::batch_select_all())
        .disabled(visible.is_empty())
        .on_click(cx.listener(|this, _, _, cx| {
            if this.rule.is_some() || this.active_tab != crate::ui::NavTab::Rules {
                return;
            }
            let revision = this.rule_revision();
            this.rule_batch
                .select_visible(&visible_ids(&list::visible(this, cx)), revision);
            cx.notify();
        }));
    let clear = Button::new("rule-batch-clear")
        .text_label(tr::batch_clear_selected())
        .disabled(state.is_empty())
        .on_click(cx.listener(|this, _, _, cx| {
            this.rule_batch.clear();
            cx.notify();
        }));
    // Nothing selected? Keep only the entry point so the toolbar above stays
    // visible on a 760×540 window; the full set appears after a selection.
    if !has_selection && pending.is_none() {
        return card(cx)
            .flex_shrink_0()
            .child(h_flex().items_center().gap_1().child(select_all));
    }

    let enable = Button::new("rule-batch-enable")
        .text_label(tr::batch_enable())
        .disabled(app.rule.is_some())
        .on_click(cx.listener(|this, _, window, cx| {
            this.batch_set_enabled(true, window, cx);
        }));
    let disable = Button::new("rule-batch-disable")
        .text_label(tr::batch_disable())
        .disabled(app.rule.is_some())
        .on_click(cx.listener(|this, _, window, cx| {
            this.batch_set_enabled(false, window, cx);
        }));
    let moves: Vec<_> = [
        (
            "rule-batch-top",
            tr::batch_top(),
            AssetIcon::ChevronsUp,
            Move::Top,
        ),
        (
            "rule-batch-up",
            tr::batch_up(),
            AssetIcon::ChevronUp,
            Move::Up,
        ),
        (
            "rule-batch-down",
            tr::batch_down(),
            AssetIcon::ChevronDown,
            Move::Down,
        ),
        (
            "rule-batch-bottom",
            tr::batch_bottom(),
            AssetIcon::ChevronsDown,
            Move::Bottom,
        ),
    ]
    .into_iter()
    .map(|(id, label, icon, how)| {
        let tip = if app.compact {
            tr::batch_move_hint()
        } else {
            label
        };
        let button = Button::new(id)
            .icon(icon)
            .tooltip(tip)
            .accessibility_label(label)
            .disabled(app.rule.is_some() || !reorder_ok)
            .on_click(cx.listener(move |this, _, window, cx| {
                this.batch_move(how, window, cx);
            }));
        if app.compact {
            button.dense()
        } else {
            button.text_label(label)
        }
    })
    .collect();
    let delete = Button::new("rule-batch-delete")
        .danger()
        .text_label(tr::batch_delete())
        .tooltip(if is_default_only {
            tr::batch_default_immutable()
        } else {
            tr::batch_delete_title()
        })
        .disabled(app.rule.is_some() || is_default_only)
        .on_click(cx.listener(|this, _, _, cx| {
            this.rule_batch.request_delete();
            cx.notify();
        }));

    let mut bar = card(cx).flex_shrink_0().gap_2().child(
        h_flex()
            .items_center()
            .gap_1()
            .flex_wrap()
            .child(select_all)
            .child(clear)
            .child(
                div()
                    .text_size(crate::ui::tokens::BODY)
                    .text_color(cx.theme().muted_foreground)
                    .child(tr::batch_selected(count)),
            )
            .child(enable)
            .child(disable)
            .child(delete)
            .children(moves),
    );

    if let Some(ids) = pending {
        bar = bar.child(
            v_flex()
                .gap_1()
                .child(
                    div()
                        .text_size(crate::ui::tokens::BODY)
                        .text_color(cx.theme().danger)
                        .child(tr::batch_delete_confirm(ids.len())),
                )
                .child(
                    h_flex()
                        .gap_1()
                        .child(
                            Button::new("rule-batch-delete-cancel")
                                .text_label(crate::i18n::common::cancel())
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.rule_batch.cancel_delete();
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new("rule-batch-delete-confirm")
                                .danger()
                                .text_label(tr::batch_delete())
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.batch_delete(window, cx);
                                })),
                        ),
                ),
        );
    }
    bar
}
