//! What to do with the ticked connections: one line below the table that is
//! only there while something is ticked. Ticks feed a redacted clipboard
//! summary, rule creation, or disconnecting active flows.
use super::{picks, tr, visible};
use crate::i18n::{common, desk};
use crate::ui::widgets::control::ControlExt;
use crate::ui::{components::selection_strip, tokens, ProxyFilterApp};
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    Disableable, IconName, StyledExt,
};
use gpui_kit::*;
use proxyfilter_core::ConnectionState;

/// Record IDs currently shown, in table order.
pub(in crate::ui::views::connections) fn visible_ids(app: &ProxyFilterApp, cx: &App) -> Vec<u64> {
    visible(app, cx).iter().map(|row| row.id).collect()
}

pub(super) fn render(app: &ProxyFilterApp, cx: &mut Context<ProxyFilterApp>) -> Option<Div> {
    let count = app.conn_batch.len();
    if count == 0 {
        return None;
    }
    let rows = visible(app, cx);
    let every = !rows.is_empty() && rows.iter().all(|row| app.conn_batch.is_selected(row.id));
    let has_active = rows
        .iter()
        .any(|row| app.conn_batch.is_selected(row.id) && row.state == ConnectionState::Active);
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
            .child(
                Button::new("conn-batch-select-all")
                    .ghost()
                    .icon(if every {
                        AssetIcon::Square
                    } else {
                        AssetIcon::Check
                    })
                    .text_label(if every {
                        common::deselect_all()
                    } else {
                        tr::batch_select_all()
                    })
                    .disabled(rows.is_empty())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let ids = visible_ids(this, cx);
                        if !ids.is_empty() && ids.iter().all(|id| this.conn_batch.is_selected(*id))
                        {
                            this.conn_batch.clear_visible(&ids);
                            this.sync_conn_hold();
                            cx.notify();
                        } else {
                            picks::tick_all(this, cx);
                        }
                    })),
            )
            .child(
                Button::new("conn-batch-disconnect")
                    .icon(AssetIcon::PlugZap)
                    .text_label(desk::disconnect_selected())
                    .disabled(!has_active)
                    .on_click(cx.listener(|this, _, _, cx| {
                        picks::disconnect_picks(this, false, cx);
                    })),
            )
            .child(
                Button::new("conn-batch-copy")
                    .icon(AssetIcon::Copy)
                    .text_label(tr::batch_copy())
                    .on_click(cx.listener(|this, _, _, cx| {
                        picks::copy_picks(this, cx);
                    })),
            )
            .child(
                Button::new("conn-batch-rule")
                    .primary()
                    .icon(AssetIcon::Split)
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
