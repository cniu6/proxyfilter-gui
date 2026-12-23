//! What to do with the ticked connections: one line below the table that is
//! only there while something is ticked. The page is read-only: ticks feed a
//! redacted clipboard summary or name programs for a new rule, and nothing
//! here ever ends a connection.
use super::{picks, tr, visible};
use crate::i18n::desk;
use crate::ui::widgets::control::ControlExt;
use crate::ui::{components::selection_strip, tokens, ProxyFilterApp};
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    IconName, StyledExt,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

/// Record IDs currently shown, in table order.
pub(in crate::ui::views::connections) fn visible_ids(app: &ProxyFilterApp, cx: &App) -> Vec<u64> {
    visible(app, cx).iter().map(|row| row.id).collect()
}

pub(super) fn render(app: &ProxyFilterApp, cx: &mut Context<ProxyFilterApp>) -> Option<Div> {
    let count = app.conn_batch.len();
    if count == 0 {
        return None;
    }
    let every = visible(app, cx).len() == count;
    Some(
        selection_strip(cx)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(tokens::BODY)
                    .font_medium()
                    .child(desk::selected_n(count)),
            )
            .when(!every, |row| {
                row.child(
                    Button::new("conn-batch-select-all")
                        .ghost()
                        .text_label(tr::batch_select_all())
                        .on_click(cx.listener(|this, _, _, cx| {
                            picks::tick_all(this, cx);
                        })),
                )
            })
            .child(
                Button::new("conn-batch-copy")
                    .icon(IconName::Copy)
                    .text_label(tr::batch_copy())
                    .on_click(cx.listener(|this, _, _, cx| {
                        picks::copy_picks(this, cx);
                    })),
            )
            .child(
                Button::new("conn-batch-rule")
                    .primary()
                    .text_label(crate::i18n::rules::programs::make_rule())
                    .on_click(cx.listener(|this, _, window, cx| {
                        picks::make_rule(this, false, window, cx);
                    })),
            )
            .child(
                Button::new("conn-batch-clear")
                    .ghost()
                    .icon(IconName::Close)
                    .tooltip(tr::batch_clear_selected())
                    .accessibility_label(tr::batch_clear_selected())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.conn_batch.clear();
                        this.sync_conn_hold();
                        cx.notify();
                    })),
            ),
    )
}
