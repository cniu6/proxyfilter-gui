//! Batch action strip for the rules list: select all filtered / clear,
//! enable, disable, move as a group and a two-step delete confirmation.
//!
//! Every action works on the stable IDs in `BatchState` and submits exactly
//! one config transaction through the shared version-checked entry point.

use super::{action_popover, batch_popovers, filter, list, nav_state, rows::RuleRow};
use crate::i18n::{common, rules as tr};
use crate::ui::widgets::control::{self, ControlExt};
use crate::ui::widgets::prose::prose;
use crate::ui::{components::selection_strip, ProxyFilterApp};
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex,
    theme::ActiveTheme,
    Disableable, IconName,
};
use gpui_kit::*;
use proxyfilter_core::{Move, TransportProtocol};

/// Visible IDs in evaluation order, including the Default rule row.
pub(in crate::ui::views::rules) fn visible_ids(rows: &[RuleRow]) -> Vec<&str> {
    rows.iter().map(|row| row.id.as_str()).collect()
}

/// True while nothing is selected and no delete waits for confirmation.
pub(in crate::ui::views::rules) fn is_idle(app: &ProxyFilterApp) -> bool {
    app.rule_batch.selected_ids().is_empty() && app.rule_batch.pending_delete().is_none()
}

/// "Select all filtered" / "Deselect all": lives in the list toolbar while
/// idle and at the head of the batch strip once something is selected.
/// The Default rule can never be selected, so a list that shows only it has
/// nothing to select and the button stays disabled.
pub(in crate::ui::views::rules) fn select_all_button(
    app: &ProxyFilterApp,
    rows: &[RuleRow],
    cx: &Context<ProxyFilterApp>,
) -> Button {
    let selectable: Vec<&str> = rows
        .iter()
        .map(|row| row.id.as_str())
        .filter(|id| *id != nav_state::DEFAULT_RULE_ID)
        .collect();
    let has_selectable = !selectable.is_empty();
    let all_selected = has_selectable && selectable.iter().all(|id| app.rule_batch.is_selected(id));
    Button::new("rule-batch-select-all")
        .text_label(if all_selected {
            common::deselect_all()
        } else {
            tr::batch_select_all()
        })
        .disabled(!has_selectable)
        .on_click(cx.listener(|this, _, _, cx| {
            if this.rule.is_some() || this.active_tab != crate::ui::NavTab::Rules {
                return;
            }
            let visible = list::visible(this, cx);
            let refs = visible_ids(&visible);
            let selectable: Vec<&str> = refs
                .iter()
                .copied()
                .filter(|id| *id != nav_state::DEFAULT_RULE_ID)
                .collect();
            if !selectable.is_empty() && selectable.iter().all(|id| this.rule_batch.is_selected(id))
            {
                this.rule_batch.clear_visible(&selectable);
            } else {
                let revision = this.rule_revision();
                this.rule_batch.select_visible(&refs, revision);
            }
            cx.notify();
        }))
}

pub(in crate::ui) fn render(
    app: &ProxyFilterApp,
    rows: &[RuleRow],
    cx: &Context<ProxyFilterApp>,
) -> Option<Div> {
    let state = &app.rule_batch;
    let ids = state.selected_ids();
    let count = ids.len();
    let pending = state.pending_delete().map(<[String]>::to_vec);
    let is_default_only = ids.len() == 1 && ids[0] == nav_state::DEFAULT_RULE_ID;
    let search = app.rule_screen.search.text(cx);
    let reorder_ok = filter::reorder_enabled_with(
        app.rule_filter,
        app.rule_group_filter.as_deref(),
        filter::ExtraFilters {
            target: app.rule_screen.target_filter.as_deref(),
            tag: app.rule_screen.tag_filter.as_deref(),
        },
        app.rule_screen.proto,
        &search,
    );

    let select_all = select_all_button(app, rows, cx);
    let selectable = rows.iter().any(|row| row.id != nav_state::DEFAULT_RULE_ID);
    let invert = Button::new("rule-batch-invert")
        .text_label(tr::batch_invert_visible())
        .disabled(app.rules_locked(cx) || !selectable)
        .on_click(cx.listener(|this, _, _, cx| {
            if this.rule.is_some() || this.active_tab != crate::ui::NavTab::Rules {
                return;
            }
            let revision = this.rule_revision();
            this.rule_batch
                .invert_visible(&visible_ids(&list::visible(this, cx)), revision);
            cx.notify();
        }));
    let clear = Button::new("rule-batch-clear")
        .text_label(tr::batch_clear_selected())
        .disabled(state.is_empty())
        .on_click(cx.listener(|this, _, _, cx| {
            this.rule_batch.clear();
            this.rule_screen.popover = None;
            cx.notify();
        }));
    // Nothing selected? The strip stays hidden and the list toolbar carries
    // the one entry point (`select_all_button`), so an idle page has no card
    // that holds a single button; the full set appears after a selection.
    if is_idle(app) {
        return None;
    }

    let enable = Button::new("rule-batch-enable")
        .text_label(tr::batch_enable())
        .disabled(app.rules_locked(cx))
        .on_click(cx.listener(|this, _, window, cx| {
            this.batch_set_enabled(true, window, cx);
        }));
    let disable = Button::new("rule-batch-disable")
        .text_label(tr::batch_disable())
        .disabled(app.rules_locked(cx))
        .on_click(cx.listener(|this, _, window, cx| {
            this.batch_set_enabled(false, window, cx);
        }));
    // 单步上移/下移不放按钮：拖动握把，或在规则行上按 Ctrl + ↑/↓。
    let moves: Vec<_> = [
        (
            "rule-batch-top",
            tr::batch_top(),
            AssetIcon::ChevronsUp,
            Move::Top,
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
            .disabled(app.rules_locked(cx) || !reorder_ok)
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
    let change_action = action_popover::button_trigger(
        app,
        Button::new("rule-batch-action")
            .text_label(tr::batch_change_action())
            .disabled(app.rules_locked(cx) || is_default_only),
        action_popover::PopoverSlot::Batch,
        action_popover::PopoverTarget::Selection,
        app.rules_locked(cx) || is_default_only,
        cx,
    );
    let proto_entity = cx.entity().downgrade();
    let change_proto = control::picker("rule-batch-proto")
        .text_label(tr::batch_change_proto())
        .disabled(app.rules_locked(cx) || is_default_only)
        .picker_menu(move |menu, _, _| {
            let mut menu = menu;
            for (proto, label) in [
                (TransportProtocol::Any, "TCP+UDP"),
                (TransportProtocol::Tcp, "TCP"),
                (TransportProtocol::Udp, "UDP"),
            ] {
                let entity = proto_entity.clone();
                menu = menu.item(control::menu_item(label).on_click(move |_, window, cx| {
                    let _ = entity.update(cx, |this, cx| {
                        this.batch_set_protocol(proto, window, cx);
                    });
                }));
            }
            menu
        });
    let move_group = batch_popovers::batch_group_trigger(
        app,
        Button::new("rule-batch-group")
            .dropdown_caret(true)
            .text_label(tr::batch_move_group())
            .disabled(app.rules_locked(cx) || is_default_only),
        app.rules_locked(cx) || is_default_only,
        cx,
    );
    let manage_tags = batch_popovers::batch_tags_trigger(
        app,
        Button::new("rule-batch-tags")
            .text_label(tr::batch_manage_tags())
            .disabled(app.rules_locked(cx) || is_default_only),
        app.rules_locked(cx) || is_default_only,
        cx,
    );
    let copy_selected = Button::new("rule-batch-copy")
        .icon(IconName::Copy)
        .text_label(crate::i18n::batch_io::copy_selected())
        .disabled(app.rules_locked(cx) || is_default_only)
        .on_click(cx.listener(|this, _, _, cx| {
            crate::ui::views::batch_io::request_copy(
                this,
                crate::ui::views::batch_io::BatchIoKind::Rules,
                cx,
            );
        }));
    let delete = Button::new("rule-batch-delete")
        .danger()
        .icon(AssetIcon::Trash)
        .text_label(tr::batch_delete())
        .tooltip(if is_default_only {
            tr::batch_default_immutable()
        } else {
            tr::batch_delete_title()
        })
        .disabled(app.rules_locked(cx) || is_default_only)
        .on_click(cx.listener(|this, _, _, cx| {
            this.rule_batch.request_delete();
            cx.notify();
        }));

    let tools = h_flex()
        .items_center()
        .gap_1()
        .flex_wrap()
        .child(select_all)
        .child(invert)
        .child(clear)
        .child(
            div()
                .text_size(crate::ui::tokens::BODY)
                .text_color(cx.theme().muted_foreground)
                .child(tr::batch_selected(count)),
        )
        .child(change_action)
        .child(enable)
        .child(disable)
        .child(change_proto)
        .child(move_group)
        .child(manage_tags)
        .child(copy_selected)
        .child(delete)
        .children(moves);
    // The confirmation comes first, on one line, so it stays in view however
    // little room the table leaves below it.
    let confirm = pending.map(|ids| {
        h_flex()
            .items_center()
            .gap_2()
            .flex_wrap()
            .child(
                div()
                    .text_size(crate::ui::tokens::BODY)
                    .text_color(cx.theme().danger)
                    .child(prose(tr::batch_delete_confirm(ids.len()))),
            )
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
            )
    });
    let bar = selection_strip(cx)
        .children(confirm.map(|line| line.w_full()))
        .child(tools);
    Some(bar)
}
