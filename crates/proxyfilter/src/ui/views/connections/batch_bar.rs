//! Batch action strip for the connections table. The page is read-only:
//! selecting rows feeds a redacted clipboard summary or names programs for a
//! new rule; no connection is ever terminated from here.

use super::{batch, tr, visible};
use crate::ui::widgets::control::ControlExt;
use crate::ui::{components::card, ProxyFilterApp};
use gpui_kit::component::{button::Button, h_flex, theme::ActiveTheme, Disableable};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

/// Record IDs currently shown, in table order.
pub(in crate::ui::views::connections) fn visible_ids(app: &ProxyFilterApp, cx: &App) -> Vec<u64> {
    visible(app, cx).iter().map(|row| row.id).collect()
}

pub(in crate::ui) fn render(app: &ProxyFilterApp, cx: &mut Context<ProxyFilterApp>) -> Div {
    let ids = visible_ids(app, cx);
    let state = &app.conn_batch;
    let count = state.len();
    let select_all = Button::new("conn-batch-select-all")
        .text_label(tr::batch_select_all())
        .disabled(ids.is_empty())
        .on_click(cx.listener(|this, _, _, cx| {
            let ids = visible_ids(this, cx);
            this.conn_batch.select_visible(&ids);
            this.sync_conn_hold();
            cx.notify();
        }));
    let clear = Button::new("conn-batch-clear")
        .text_label(tr::batch_clear_selected())
        .disabled(state.is_empty())
        .on_click(cx.listener(|this, _, _, cx| {
            this.conn_batch.clear();
            this.conn_selected = None;
            this.sync_conn_hold();
            cx.notify();
        }));
    let copy = Button::new("conn-batch-copy")
        .text_label(tr::batch_copy())
        .disabled(state.is_empty())
        .on_click(cx.listener(|this, _, _, cx| {
            let rows = visible(this, cx);
            let ids = this.conn_batch.selected_ids();
            let picked: Vec<_> = rows.into_iter().filter(|r| ids.contains(&r.id)).collect();
            if picked.is_empty() {
                return;
            }
            let text = batch::summary(&picked);
            cx.write_to_clipboard(ClipboardItem::new_string(text));
            this.message(tr::batch_copied(picked.len()));
            cx.notify();
        }));
    let rule = Button::new("conn-batch-rule")
        .text_label(crate::i18n::rules::programs::make_rule())
        .disabled(state.is_empty())
        .on_click(cx.listener(|this, _, window, cx| {
            super::row_menu::rule_from_ticked(this, window, cx);
        }));
    card(cx)
        .flex_shrink_0()
        .gap_1p5()
        .child(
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
                .child(copy)
                .child(rule)
                .when(app.conn_held, |row| {
                    row.child(
                        div()
                            .text_size(crate::ui::tokens::CAPTION)
                            .text_color(cx.theme().muted_foreground)
                            .child(tr::batch_holding()),
                    )
                }),
        )
        .when(app.conn_logs, |bar| {
            bar.child(
                div()
                    .text_size(crate::ui::tokens::CAPTION)
                    .text_color(cx.theme().muted_foreground)
                    .child(tr::batch_summary(count)),
            )
        })
}
