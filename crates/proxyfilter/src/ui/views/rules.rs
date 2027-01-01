//! Saved policy, local drafts and offline previews have distinct lifetimes.
mod action_popover;
mod actions;
mod bar;
mod batch;
mod batch_bar;
mod batch_popovers;
#[cfg(test)]
mod batch_tests;
mod decision;
mod detail;
mod draft_bar;
mod editor;
mod filter;
mod list;
mod model;
mod nav_state;
mod pickers;
mod preview;
pub(in crate::ui) mod proc_modal;
mod processes;
mod rows;
mod screen;
mod templates;
mod toolbar;

pub(in crate::ui) use batch::BatchState;
pub(in crate::ui) use preview::TestFlow;
pub(in crate::ui) use rows::{classify_host, ActionKind, HostItem, HostKind};
pub(in crate::ui) use screen::{InlineFields, Screen, StashedPopover};

use crate::i18n::rules as tr;
use crate::ui::tokens::{TABLE_HEADER_H, TABLE_ROW_H};
use crate::ui::widgets::{control::ControlExt, side_panel};
use crate::ui::{fields, NavTab, ProxyFilterApp, RuleFilter};
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::{button::Button, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfilter_core::{TransportProtocol, DEFAULT_RULE_ID};

/// The table's name in the preferences file.
pub(in crate::ui) const TABLE: &str = list::KEY;

pub(super) type FilterLabel = fn() -> &'static str;

pub(super) const FILTERS: [(RuleFilter, FilterLabel); 7] = [
    (RuleFilter::All, tr::all),
    (RuleFilter::Direct, tr::direct),
    (RuleFilter::Proxy, tr::proxy),
    (RuleFilter::DirectNic, tr::direct_nic),
    (RuleFilter::Block, tr::block),
    (RuleFilter::Enabled, tr::enabled_only),
    (RuleFilter::Disabled, tr::disabled),
];

pub(in crate::ui::views) fn visible_rule_rows(
    app: &ProxyFilterApp,
    cx: &App,
) -> Vec<rows::RuleRow> {
    list::visible(app, cx)
}

impl ProxyFilterApp {
    /// Open the editor of the built-in Default rule.
    pub(in crate::ui) fn edit_default_rule(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        actions::open_default_editor(self, window, cx);
    }

    pub(in crate::ui) fn open_rule_editor(&mut self) {
        self.rule_screen.reminders_seen = self.rule_screen.reminders;
        self.rule_screen.clear_pickers();
        self.rule_screen.alternate = ScrollHandle::new();
        self.show_rule_editor(true);
    }

    fn show_rule_editor(&mut self, edit: bool) {
        if self.rule.is_some() && edit != self.rule_screen.editor.is_some() {
            self.page_scrolls
                .swap_viewport(NavTab::Rules, &mut self.rule_screen.alternate);
            // Collapsing or closing the editor clears every picker too.
            if edit {
                self.rules_hovered = false;
                self.rules_frozen_hits = None;
            } else {
                self.rule_screen.clear_pickers();
                self.proc_modal = None;
            }
            // The filtered saved rules stay beside the form as read-only context.
            self.rule_screen.editor =
                edit.then(|| model::Page::new(&self.core.config.read(), self.rule_filter));
            self.confirm = None;
            self.interfaces = None;
        }
    }

    pub(in crate::ui) fn begin_inline_edit(&mut self) {
        self.rule_screen.clear_pickers();
        self.rule_screen.inline = Some(InlineFields::default());
        self.rule_screen.reminders_seen = self.rule_screen.reminders;
    }

    /// Whether the list's controls stay off for the open draft. Details
    /// opened for editing and not yet changed hold nothing back.
    pub(in crate::ui) fn rules_locked(&self, cx: &App) -> bool {
        self.rule.is_some() && (self.rule_screen.inline.is_none() || self.rule_holds_work(cx))
    }

    /// Whether the open draft has work another action must not drop.
    pub(in crate::ui) fn rule_holds_work(&self, cx: &App) -> bool {
        self.rule
            .as_ref()
            .is_some_and(|draft| draft.holds_work(self.saved_original(draft).is_some(), cx))
    }

    /// Make room for another draft: one with nothing to lose just closes.
    /// `false` when an edited draft stays, and the way back is pointed out.
    pub(in crate::ui) fn give_up_untouched_rule(&mut self, cx: &mut Context<Self>) -> bool {
        if self.rule.is_none() {
            return true;
        }
        if self.rule_holds_work(cx) {
            self.remind_of_draft(cx);
            return false;
        }
        self.close_rule_editor();
        true
    }

    pub(in crate::ui) fn remind_of_draft(&mut self, cx: &mut Context<Self>) {
        self.rule_screen.reminders = self.rule_screen.reminders.wrapping_add(1);
        cx.notify();
    }

    /// Back to the list: a draft with changes waits there, any other is gone.
    pub(in crate::ui) fn leave_rule_editor(&mut self, cx: &mut Context<Self>) {
        if self.rule_holds_work(cx) {
            self.show_rule_editor(false);
            self.remind_of_draft(cx);
        } else {
            self.close_rule_editor();
        }
        cx.notify();
    }

    pub(in crate::ui) fn resume_rule_editor(&mut self, cx: &mut Context<Self>) {
        // A draft from the details moves into the editor as it is.
        self.rule_screen.inline = None;
        self.show_rule_editor(true);
        cx.notify();
    }

    /// A row of the saved list beside the editor was clicked.
    pub(in crate::ui) fn open_beside_editor(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(draft) = &self.rule else {
            return;
        };
        let open = if draft.is_default {
            id == DEFAULT_RULE_ID
        } else {
            draft.original_id() == Some(id)
        };
        if open {
            return;
        }
        // The bar in the editor says why; the selection stays with the draft.
        if self.rule_holds_work(cx) {
            self.remind_of_draft(cx);
            return;
        }
        if id == DEFAULT_RULE_ID {
            self.edit_default_rule(window, cx);
            return;
        }
        let rule = self
            .core
            .config
            .read()
            .rules
            .iter()
            .find(|r| r.id == id)
            .cloned();
        if let Some(rule) = rule {
            self.rule_screen.selected = Some(rule.id.clone());
            self.edit_rule(rule, window, cx);
        }
    }

    /// Only successful publication or a separately confirmed discard closes the draft.
    pub(in crate::ui) fn close_rule_editor(&mut self) {
        if self.rule_screen.inline.take().is_some() {
            self.rule_screen.clear_pickers();
            self.proc_modal = None;
        }
        self.show_rule_editor(false);
        self.rule = None;
    }

    /// Open the editor for an existing rule, keeping its evaluation position.
    pub(in crate::ui) fn edit_rule(
        &mut self,
        rule: proxyfilter_core::RoutingRule,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.begin_rule(
            Some(rule.clone()),
            String::new(),
            rule.action.clone(),
            window,
            cx,
        );
    }

    /// Duplicate a rule into a fresh draft placed right after the original.
    pub(in crate::ui) fn clone_rule(
        &mut self,
        rule: &proxyfilter_core::RoutingRule,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let clone = rows::clone_spec(rule, fields::fresh_id("rule"));
        let after = rule.id.clone();
        if self.begin_rule(Some(clone), String::new(), rule.action.clone(), window, cx) {
            if let Some(draft) = &mut self.rule {
                draft.clone_after(after);
            }
        }
    }

    /// After a save or a move, select the rule and scroll the table to it.
    pub(in crate::ui) fn reveal_saved_rule(&mut self, id: &str, cx: &App) {
        self.rule_screen.selected = Some(id.to_owned());
        if let Some(position) = list::item_index_of(list::visible(self, cx), id) {
            self.rule_screen
                .scroll
                .scroll_to_item(position, ScrollStrategy::Nearest);
        }
    }

    /// Move a rule (including the built-in Default rule) inside the unified
    /// evaluation order, then normalize priorities.
    pub(in crate::ui) fn reorder_rule(
        &mut self,
        id: &str,
        how: proxyfilter_core::Move,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let rule_id = id.to_owned();
        let target_id = rule_id.clone();
        self.try_config(
            tr::reorder_message(),
            window,
            cx,
            move |cfg| {
                proxyfilter_core::move_entry(
                    &mut cfg.rules,
                    &mut cfg.default_rule_priority,
                    &rule_id,
                    how,
                )
                .map(|_| ())
            },
            move |app, ok, cx| {
                if ok {
                    app.reveal_saved_rule(&target_id, cx);
                }
            },
        );
        cx.notify();
    }

    /// Drag-and-drop move any rule (including Default) directly onto another
    /// rule's priority slot.
    pub(in crate::ui) fn reorder_rule_to(
        &mut self,
        from_id: &str,
        to_id: &str,
        top: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if (from_id == to_id && !top) || from_id.is_empty() || to_id.is_empty() {
            return;
        }
        if self.rule_batch.is_selected(from_id) && self.rule_batch.len() > 1 {
            let dragged = from_id.to_owned();
            let target = to_id.to_owned();
            self.apply_selected_rules(window, cx, tr::reorder_message(), false, move |cfg, ids| {
                if top {
                    batch::apply_move(cfg, ids, proxyfilter_core::Move::Top)
                } else {
                    batch::apply_drag_move_to(cfg, &dragged, &target, ids)
                }
            });
            return;
        }
        let source_id = from_id.to_owned();
        let target_id = to_id.to_owned();
        let reveal_id = source_id.clone();
        self.try_config(
            tr::reorder_message(),
            window,
            cx,
            move |cfg| {
                if top {
                    proxyfilter_core::move_entry(
                        &mut cfg.rules,
                        &mut cfg.default_rule_priority,
                        &source_id,
                        proxyfilter_core::Move::Top,
                    )
                } else {
                    batch::apply_drop_below(cfg, &source_id, &target_id)
                }
                .map(|_| ())
            },
            move |app, ok, cx| {
                if ok {
                    app.reveal_saved_rule(&reveal_id, cx);
                }
            },
        );
        cx.notify();
    }
    pub(in crate::ui) fn sync_rule_selection(&mut self, cx: &App) {
        let revision = self.core.config_revision();
        if self.rule_batch.revision != revision {
            self.rule_batch.clear();
            self.rule_batch.revision = revision;
        } else if !self.rule_batch.is_empty() {
            let rows = list::visible(self, cx);
            self.rule_batch
                .retain_visible(&batch_bar::visible_ids(&rows));
        }
    }

    fn rule_revision(&mut self) -> u64 {
        let revision = self.core.config_revision();
        if self.rule_batch.revision != revision {
            self.rule_batch.clear();
            self.rule_batch.revision = revision;
        }
        revision
    }

    pub(in crate::ui) fn reset_rule_filters(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.rule_filter = RuleFilter::All;
        self.rule_group_filter = None;
        self.rule_screen.target_filter = None;
        self.rule_screen.tag_filter = None;
        self.rule_screen.proto = TransportProtocol::Any;
        self.rule_screen.popover = None;
        self.rule_screen.search.set_text("", window, cx);
        self.rule_screen.scroll_to_top();
        self.sync_rule_selection(cx);
    }

    fn apply_selected_rules(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        success: &'static str,
        clear_after: bool,
        edit: impl FnOnce(&mut proxyfilter_core::AppConfig, &[String]) -> usize,
    ) {
        if self.active_tab != NavTab::Rules || !self.give_up_untouched_rule(cx) {
            return;
        }
        let revision = self.rule_revision();
        let rows = list::visible(self, cx);
        self.rule_batch
            .retain_visible(&batch_bar::visible_ids(&rows));
        let ids = self.rule_batch.selected_ids();
        if ids.is_empty() {
            return;
        }
        let frame = self.frame();
        if !self.allows(frame) {
            return;
        }
        let mut candidate = self.core.config.read().clone();
        if edit(&mut candidate, &ids) == 0 {
            return;
        }
        self.apply_async(frame, candidate, success, window, cx, move |app, ok, cx| {
            if ok && app.rule_batch.revision == revision {
                if clear_after {
                    app.rule_batch.clear_selection();
                }
                app.rule_batch.revision = app.core.config_revision();
                app.sync_rule_selection(cx);
            }
        });
    }

    fn batch_set_enabled(&mut self, enabled: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.apply_selected_rules(window, cx, tr::updated(), false, |cfg, ids| {
            batch::apply_enabled(cfg, ids, enabled)
        });
    }

    pub(super) fn group_set_enabled(
        &mut self,
        ids: Vec<String>,
        enabled: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if ids.is_empty() || !self.give_up_untouched_rule(cx) {
            return;
        }
        let frame = self.frame();
        if !self.allows(frame) {
            return;
        }
        let batch_rev = self.rule_batch.revision;
        let mut candidate = self.core.config.read().clone();
        if batch::apply_enabled(&mut candidate, &ids, enabled) == 0 {
            return;
        }
        self.apply_async(
            frame,
            candidate,
            tr::updated(),
            window,
            cx,
            move |app, ok, cx| {
                if ok && app.rule_batch.revision == batch_rev {
                    app.rule_batch.revision = app.core.config_revision();
                    app.sync_rule_selection(cx);
                }
            },
        );
    }

    pub(super) fn batch_set_protocol(
        &mut self,
        proto: TransportProtocol,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.apply_selected_rules(
            window,
            cx,
            tr::batch_proto_updated(),
            false,
            move |cfg, ids| batch::apply_protocol(cfg, ids, proto),
        );
    }

    pub(super) fn batch_set_group(
        &mut self,
        group: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.apply_selected_rules(
            window,
            cx,
            tr::batch_group_updated(),
            false,
            move |cfg, ids| batch::apply_assign_group(cfg, ids, group),
        );
    }

    pub(super) fn batch_edit_tags(
        &mut self,
        add: Vec<String>,
        remove: Vec<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.active_tab != NavTab::Rules || !self.give_up_untouched_rule(cx) {
            return;
        }
        let revision = self.rule_revision();
        let rows = list::visible(self, cx);
        self.rule_batch
            .retain_visible(&batch_bar::visible_ids(&rows));
        let ids = self.rule_batch.selected_ids();
        if ids.is_empty() {
            return;
        }
        let frame = self.frame();
        if !self.allows(frame) {
            return;
        }
        let mut candidate = self.core.config.read().clone();
        let (changed, skipped) = batch::apply_tags_edit(&mut candidate, &ids, &add, &remove);
        if changed == 0 {
            if skipped > 0 {
                self.message(tr::batch_tags_skipped(skipped));
            }
            return;
        }
        self.apply_async(
            frame,
            candidate,
            tr::batch_tags_updated(),
            window,
            cx,
            move |app, ok, cx| {
                if ok {
                    if skipped > 0 {
                        app.message(tr::batch_tags_skipped(skipped));
                    }
                    if app.rule_batch.revision == revision {
                        app.rule_batch.revision = app.core.config_revision();
                        app.sync_rule_selection(cx);
                    }
                }
            },
        );
    }

    pub(super) fn rename_rule_group(
        &mut self,
        old_name: &str,
        new_name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.give_up_untouched_rule(cx) {
            return;
        }
        let frame = self.frame();
        if !self.allows(frame) {
            return;
        }
        let batch_rev = self.rule_batch.revision;
        let target = new_name.trim().to_owned();
        let mut candidate = self.core.config.read().clone();
        if batch::apply_rename_group(&mut candidate, old_name, &target) == 0 {
            return;
        }
        let was_filtered = self.rule_group_filter.as_deref() == Some(old_name);
        self.apply_async(
            frame,
            candidate,
            tr::batch_group_updated(),
            window,
            cx,
            move |app, ok, cx| {
                if ok {
                    if was_filtered {
                        app.rule_group_filter = Some(target);
                    }
                    if app.rule_batch.revision == batch_rev {
                        app.rule_batch.revision = app.core.config_revision();
                        app.sync_rule_selection(cx);
                    }
                }
            },
        );
    }

    pub(super) fn dissolve_rule_group(
        &mut self,
        group_name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.give_up_untouched_rule(cx) {
            return;
        }
        let frame = self.frame();
        if !self.allows(frame) {
            return;
        }
        let batch_rev = self.rule_batch.revision;
        let mut candidate = self.core.config.read().clone();
        if batch::apply_dissolve_group(&mut candidate, group_name) == 0 {
            return;
        }
        let was_filtered = self.rule_group_filter.as_deref() == Some(group_name);
        self.apply_async(
            frame,
            candidate,
            tr::batch_group_updated(),
            window,
            cx,
            move |app, ok, cx| {
                if ok {
                    if was_filtered {
                        app.rule_group_filter = None;
                    }
                    if app.rule_batch.revision == batch_rev {
                        app.rule_batch.revision = app.core.config_revision();
                        app.sync_rule_selection(cx);
                    }
                }
            },
        );
    }

    pub(super) fn drop_rule_into_group(
        &mut self,
        from_id: &str,
        group_name: &str,
        after_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if from_id.is_empty() || from_id == DEFAULT_RULE_ID || !self.give_up_untouched_rule(cx) {
            return;
        }
        let revision = self.rule_revision();
        let rows = list::visible(self, cx);
        self.rule_batch
            .retain_visible(&batch_bar::visible_ids(&rows));
        let ids = if self.rule_batch.is_selected(from_id) && self.rule_batch.len() > 1 {
            self.rule_batch.selected_ids()
        } else {
            vec![from_id.to_owned()]
        };
        let frame = self.frame();
        if !self.allows(frame) {
            return;
        }
        let mut candidate = self.core.config.read().clone();
        let changed = batch::apply_assign_group(&mut candidate, &ids, Some(group_name.to_owned()));
        let moved = batch::apply_gather_after(&mut candidate, after_id, &ids);
        if changed == 0 && moved == 0 {
            return;
        }
        self.apply_async(
            frame,
            candidate,
            tr::updated(),
            window,
            cx,
            move |app, ok, cx| {
                if ok && app.rule_batch.revision == revision {
                    app.rule_batch.clear_selection();
                    app.rule_batch.revision = app.core.config_revision();
                    app.sync_rule_selection(cx);
                }
            },
        );
    }

    fn batch_move(
        &mut self,
        how: proxyfilter_core::Move,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.apply_selected_rules(window, cx, tr::reorder_message(), false, |cfg, ids| {
            batch::apply_move(cfg, ids, how)
        });
    }

    fn batch_delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(confirmed) = self.rule_batch.take_delete() else {
            return;
        };
        self.apply_selected_rules(window, cx, tr::updated(), true, |cfg, ids| {
            if ids == confirmed {
                batch::apply_remove(cfg, ids)
            } else {
                0
            }
        });
    }

    /// Activate a focused rule row from the keyboard. Space selects it;
    /// Ctrl+Arrow performs the same single-step move as the row grip, first
    /// clearing filters so the move applies to the unfiltered order.
    pub(in crate::ui) fn rule_row_key(
        &mut self,
        id: &str,
        intent: batch::RowKey,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.give_up_untouched_rule(cx) || self.active_tab != NavTab::Rules {
            return;
        }
        match intent {
            batch::RowKey::None => return,
            batch::RowKey::Toggle => {
                if id == DEFAULT_RULE_ID {
                    return;
                }
                let revision = self.rule_revision();
                let rows = list::visible(self, cx);
                let ids = batch_bar::visible_ids(&rows);
                if !ids.contains(&id) {
                    return;
                }
                self.rule_batch.toggle(id, false, &ids, revision);
                self.rule_screen.selected = self.rule_batch.is_selected(id).then(|| id.to_owned());
            }
            batch::RowKey::ClearFilterAndMove(how) => {
                self.reset_rule_filters(window, cx);
                self.reveal_saved_rule(id, cx);
                self.reorder_rule(id, how, window, cx);
            }
        }
        self.confirm = None;
        cx.notify();
    }
}

pub(crate) fn render(app: &ProxyFilterApp, cx: &mut Context<ProxyFilterApp>) -> Div {
    if let (Some(draft), Some(page)) = (&app.rule, &app.rule_screen.editor) {
        let form = editor::render(app, draft, page, cx);
        return if app.compact {
            form
        } else {
            h_flex()
                .gap_3()
                .items_start()
                .child(list::context(app, page, cx).w(px(308.)).flex_shrink_0())
                .child(form.min_w_0().flex_1())
        };
    }
    let all = list::visible(app, cx);
    // A press on the list first settles an open draft: an untouched one
    // closes, an edited one stays, swallows the press and is pointed out.
    let settle = || {
        cx.listener(|this, _: &MouseDownEvent, _, cx| {
            if !this.give_up_untouched_rule(cx) {
                cx.stop_propagation();
            }
        })
    };
    let (settle_table, settle_batch) = (settle(), settle());
    // The bar above the table only lets an untouched draft from the details go.
    let settle_bar = cx.listener(|this, _: &MouseDownEvent, _, cx| {
        if this.rule_screen.inline.is_some() && !this.rule_holds_work(cx) {
            this.close_rule_editor();
            cx.notify();
        }
    });
    let inline = detail::editing_inline(app);
    let mut view = v_flex()
        .flex_1()
        .min_h_0()
        .gap_2p5()
        .child(
            div()
                .flex_shrink_0()
                .capture_any_mouse_down(settle_bar)
                .child(bar::render(app, toolbar::render(app, &all, cx), cx)),
        )
        .child(toolbar::filters(app, &all, cx));
    if app.rule.is_some() && !inline {
        view = view.child(draft_bar::over_list(app, cx));
    }
    if app.rule_screen.preview {
        view = view.child(preview::render(app, cx));
    }
    let table = list::render(app, &all, cx);
    // When the page scrolls as a whole (preview open) the table
    // keeps a comfortable height of its own instead of filling the window.
    let table = if app.rules_fill_viewport() {
        // Keep some rows on screen whatever opens below the list.
        let rows = if inline && !details_beside(app) {
            3.
        } else {
            8.
        };
        table.min_h(TABLE_HEADER_H + TABLE_ROW_H * rows)
    } else {
        // The page scrolls here: a shorter table keeps the details in sight.
        let height = match (detail::wanted(app), inline) {
            (false, _) => 420.,
            (true, false) => 300.,
            (true, true) => 220.,
        };
        table.flex_none().h(px(height))
    };
    let table = table.capture_any_mouse_down(settle_table);
    let beside = details_beside(app);
    view = if beside && detail::wanted(app) {
        let details = div()
            .id("rule-details")
            .size_full()
            .overflow_y_scroll()
            .child(detail::render(app, &all, false, cx).min_h_full());
        view.child(
            h_flex()
                .flex_1()
                .min_h_0()
                .items_stretch()
                .gap(side_panel::GAP)
                .child(table)
                .child(side_panel::beside(app, details, cx)),
        )
    } else {
        view.child(table)
    };
    if all.is_empty() {
        let reset = crate::ui::widgets::control::refresh_button(
            "reset-rule-filters-spin",
            Button::new("reset-rule-filters")
                .icon(AssetIcon::RefreshCcw)
                .text_label(tr::empty_hero_clear_filter()),
            cx.listener(|this, _, window, cx| {
                this.reset_rule_filters(window, cx);
                cx.notify();
            }),
            AssetIcon::RefreshCcw,
            false,
            cx,
        );
        view = view.child(h_flex().justify_center().child(reset));
    }
    // Below the list, so ticking the first box never moves the rows under the
    // pointer (a following Shift-click lands on the intended row). The batch
    // and detail bars share what the list leaves and scroll inside it.
    let below = !beside && detail::wanted(app);
    // While a condition is edited below the list, the batch bar gives the
    // details its room.
    let batch = batch_bar::render(app, &all, cx)
        .filter(|_| !(below && inline))
        .map(|bar| div().capture_any_mouse_down(settle_batch).child(bar));
    if batch.is_some() || below {
        view = view.child(
            // Keep the batch bar (and its delete confirmation) whole up to a
            // cap; the table gives way first, down to its own minimum.
            div()
                .id("rules-below")
                .flex_shrink_0()
                .max_h(relative(if inline {
                    BELOW_EDIT_SHARE
                } else {
                    BELOW_MAX_SHARE
                }))
                .overflow_y_scroll()
                .child(
                    v_flex()
                        .gap_2p5()
                        // Right under the row they describe.
                        .when(below, |column| {
                            column.child(detail::render(app, &all, true, cx))
                        })
                        .children(batch),
                ),
        );
    }
    view
}

/// From this page width the details sit beside the list.
const BESIDE_FROM: Pixels = px(1000.);

fn details_beside(app: &ProxyFilterApp) -> bool {
    app.content_w >= BESIDE_FROM && app.rules_fill_viewport()
}

/// Width the details take from the list right now.
fn details_room(app: &ProxyFilterApp) -> Pixels {
    if details_beside(app) && detail::wanted(app) {
        app.desk.details_width() + side_panel::GAP
    } else {
        px(0.)
    }
}

/// Share of the page the batch and detail bars take below the table before
/// they scroll.
const BELOW_MAX_SHARE: f32 = 0.45;
/// The same while a condition is edited there.
const BELOW_EDIT_SHARE: f32 = 0.68;

impl ProxyFilterApp {
    /// The id of the saved rule a draft edits. A clone carries a fresh id that
    /// is not saved yet, so it has none.
    pub(in crate::ui) fn saved_original<'a>(
        &self,
        draft: &'a crate::ui::rule_draft::RuleDraft,
    ) -> Option<&'a str> {
        draft
            .original_id()
            .filter(|id| self.core.config.read().rules.iter().any(|r| r.id == *id))
    }

    /// The saved list is on screen, not the editor.
    pub(in crate::ui) fn rules_listed(&self) -> bool {
        self.rule_screen.editor.is_none()
    }

    /// The rules page fills the window (only the table scrolls) unless the
    /// editor or preview adds content below.
    pub(in crate::ui) fn rules_fill_viewport(&self) -> bool {
        self.tables_fill() && self.rule_screen.editor.is_none() && !self.rule_screen.preview
    }
}
