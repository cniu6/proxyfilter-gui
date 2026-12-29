//! In-page confirmation for batch deletion. The shared global `Confirm` modal
//! is owned by the shell and cannot carry a selection snapshot, so this card
//! lives with the table and rechecks ids and config revision on confirmation.
use super::batch;
use super::tr;
use crate::ui::widgets::control::ControlExt;
use crate::ui::widgets::prose::prose;
use crate::ui::ProxyFilterApp;
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex,
    theme::ActiveTheme,
    v_flex, StyledExt,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

/// Who still uses the entries: pressing a line opens that rule, group, chain
/// or port, so the reference can be changed there.
pub(in crate::ui) fn reference_list(
    blockers: &[batch::DeleteBlocker],
    cx: &Context<ProxyFilterApp>,
) -> impl IntoElement {
    v_flex()
        .id("proxy-references")
        .max_h(px(200.))
        .overflow_y_scroll()
        .gap_1p5()
        .children(blockers.iter().enumerate().map(|(ix, blocker)| {
            let to = blocker.clone();
            Button::new(("proxy-reference", ix))
                .w_full()
                .flex_shrink_0()
                .icon(AssetIcon::ArrowRight)
                .text_label(blocker.text())
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.open_reference(&to, window, cx);
                }))
        }))
}

pub(super) fn banner(app: &ProxyFilterApp, cx: &mut Context<ProxyFilterApp>) -> Option<Div> {
    let ids = app.node_batch.pending_delete()?.to_vec();
    let revision = app.node_batch.pending_delete_revision()?;
    let cfg = app.core.config.read();
    let blockers = batch::delete_blockers(&cfg, &ids);
    let label_of = |id: &str| -> String {
        cfg.proxies
            .iter()
            .find(|node| node.id == id)
            .map(|node| node.name.clone())
            .or_else(|| {
                cfg.proxy_groups
                    .iter()
                    .find(|group| group.id == id)
                    .map(|group| group.name.clone())
            })
            .or_else(|| {
                cfg.proxy_chains
                    .iter()
                    .find(|chain| chain.id == id)
                    .map(|chain| chain.name.clone())
            })
            .unwrap_or_else(|| id.to_owned())
    };
    let names: Vec<String> = ids.iter().map(|id| label_of(id)).collect();
    let body = if blockers.is_empty() {
        SharedString::default()
    } else {
        SharedString::from(tr::blocked_delete_hint())
    };
    let mut details = v_flex()
        .id("proxy-delete-summary")
        .max_h(px(102.))
        .overflow_y_scroll()
        .gap_1();
    for name in &names {
        details = details.child(
            div()
                .text_size(crate::ui::tokens::CAPTION)
                .child(name.clone()),
        );
    }
    Some(
        div()
            .p_3()
            .rounded(px(8.))
            .border_1()
            .border_color(cx.theme().danger)
            .bg(cx.theme().background)
            .child(
                v_flex()
                    .gap_2()
                    .child(
                        div()
                            .text_size(crate::ui::tokens::BODY)
                            .font_medium()
                            .child(if blockers.is_empty() {
                                tr::confirm_batch_delete(ids.len())
                            } else {
                                tr::blocked_delete_title().to_owned()
                            }),
                    )
                    .when(!body.is_empty(), |panel| {
                        panel.child(div().text_size(crate::ui::tokens::BODY).child(prose(body)))
                    })
                    .child(details)
                    .when(!blockers.is_empty(), |panel| {
                        panel.child(reference_list(&blockers, cx))
                    })
                    .child(
                        h_flex()
                            .justify_end()
                            .gap_2()
                            .child(
                                Button::new("proxy-batch-delete-cancel")
                                    .text_label(crate::i18n::common::cancel())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.node_batch.cancel_delete();
                                        cx.notify();
                                    })),
                            )
                            .when(blockers.is_empty(), |row| {
                                row.child(
                                    Button::new("proxy-batch-delete-confirm")
                                        .danger()
                                        .icon(AssetIcon::Trash)
                                        .text_label(crate::i18n::common::delete())
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            let ids = ids.clone();
                                            this.confirm_batch_delete(ids, revision, window, cx);
                                        })),
                                )
                            }),
                    ),
            ),
    )
}
