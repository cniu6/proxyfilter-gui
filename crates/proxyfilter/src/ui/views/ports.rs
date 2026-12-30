//! Independent proxy ports page. Committed values come only from `AppConfig`;
//! drafts, selections and confirmations live in the window-local [`State`].
//! No file, system or network work happens in render.
mod account;
mod auth;
mod confirm;
mod editor;
mod forwards;
mod kind;
mod listens;
mod main_port;
pub(in crate::ui) mod model;
mod reuse;
mod rows;
mod validate;

use self::model::Pending;
pub(in crate::ui) use self::model::{Draft, RouteChoice, State};
use crate::i18n::ports as tr;
use crate::ui::components::{card, hint};
use crate::ui::widgets::control::{refresh_button, ControlExt};
use crate::ui::widgets::reorder::reorder_hint;
use crate::ui::ProxyFilterApp;
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex,
    theme::ActiveTheme,
    v_flex, Disableable, StyledExt,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfilter_core::{AppConfig, MAX_PROXY_PORTS};

/// Called from the coordinator for `NavTab::Ports`.
pub(in crate::ui) fn render(app: &ProxyFilterApp, cx: &mut Context<ProxyFilterApp>) -> Div {
    let (_, cfg) = app.core.config_snapshot();
    if let Some(draft) = &app.ports.draft {
        return editor::render(app, draft, &cfg, cx);
    }
    if let Some(fwd_draft) = &app.ports.forward_draft {
        return forwards::editor(app, fwd_draft, &cfg, cx);
    }
    let nics = app.ports.nics.clone().unwrap_or_default();
    let mut page = v_flex()
        .flex_1()
        .min_h_0()
        .gap_2p5()
        .child(toolbar(app, &cfg, cx));
    // The port a new install already has comes first in the same list.
    let mut list = card(cx).child(main_port::row(app, &cfg, cx));
    if cfg.proxy_ports.is_empty() {
        list = list.child(hint(tr::no_ports(), cx));
    } else {
        list = list
            .child(rows::render(app, &cfg, &nics, cx))
            .child(reorder_hint(tr::drag_reorder(), cx));
    }
    page = page
        .child(list)
        .child(forwards::section(app, &cfg, &nics, cx));
    page
}

fn toolbar(app: &ProxyFilterApp, cfg: &AppConfig, cx: &Context<ProxyFilterApp>) -> Div {
    let selected = app.ports.selected.len();
    let full = cfg.proxy_ports.len() >= MAX_PROXY_PORTS;
    let nic_label = if app.ports.refreshing {
        tr::nic_refreshing()
    } else if app.ports.nics.as_ref().is_some_and(|n| n.is_empty()) {
        tr::nic_unavailable()
    } else {
        tr::refresh_nics()
    };
    let mut actions = h_flex()
        .items_center()
        .gap_2()
        .flex_wrap()
        .child(refresh_button(
            "ports-refresh-nics-spin",
            Button::new("ports-refresh-nics")
                .icon(AssetIcon::RefreshCw)
                .text_label(nic_label)
                .disabled(app.ports.refreshing),
            cx.listener(|this, _, window, cx| {
                model::spawn_nic_refresh(&mut this.ports, window, cx);
            }),
            AssetIcon::RefreshCw,
            app.ports.refreshing,
            cx,
        ));
    if selected > 0 {
        actions = actions
            .child(
                Button::new("ports-bulk-start")
                    .icon(AssetIcon::Play)
                    .text_label(tr::bulk_start())
                    .disabled(
                        !cfg.proxy_ports
                            .iter()
                            .any(|p| !p.enabled && app.ports.selected.contains(&p.id)),
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        let ids = this.ports.selected.clone();
                        let revision = this.core.config_revision();
                        this.ports.pending = Some(Pending::Start { ids, revision });
                        cx.notify();
                    })),
            )
            .child(
                Button::new("ports-bulk-stop")
                    .icon(AssetIcon::Square)
                    .text_label(tr::bulk_stop())
                    .disabled(
                        !cfg.proxy_ports
                            .iter()
                            .any(|p| p.enabled && app.ports.selected.contains(&p.id)),
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        let ids = this.ports.selected.clone();
                        let revision = this.core.config_revision();
                        this.ports.pending = Some(Pending::Stop { ids, revision });
                        cx.notify();
                    })),
            )
            .child(
                Button::new("ports-bulk-delete")
                    .danger()
                    .icon(AssetIcon::Trash)
                    .text_label(tr::bulk_delete())
                    .on_click(cx.listener(|this, _, _, cx| {
                        let ids = this.ports.selected.clone();
                        let revision = this.core.config_revision();
                        this.ports.pending = Some(Pending::Delete { ids, revision });
                        cx.notify();
                    })),
            );
    }
    actions = actions.child(
        Button::new("ports-add")
            .primary()
            .icon(AssetIcon::Plus)
            .text_label(tr::add())
            .disabled(full)
            .on_click(cx.listener(|this, _, window, cx| {
                let (revision, cfg) = this.core.config_snapshot();
                let draft = model::Draft::new(None, revision, window, cx);
                draft.listen_field().set_text(
                    model::suggest_address(&cfg, &draft.original.listen_addr),
                    window,
                    cx,
                );
                this.page_scrolls.reset(crate::ui::NavTab::Ports);
                this.ports.draft = Some(draft);
                this.ports.error = None;
                cx.notify();
            })),
    );

    let mut card_view = card(cx).child(
        h_flex()
            .items_center()
            .justify_between()
            .gap_3()
            .flex_wrap()
            .child(
                v_flex()
                    .gap_0p5()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .text_size(crate::ui::tokens::SECTION_TITLE)
                            .font_semibold()
                            .child(tr::title()),
                    )
                    .child(hint(tr::subtitle(), cx)),
            )
            .child(actions.when(app.compact && selected > 0, |a| a.w_full())),
    );
    if selected > 0 {
        card_view = card_view.child(hint(tr::selected(selected), cx));
    }
    if full {
        card_view = card_view.child(hint(tr::max_reached(), cx));
    }
    if let Some(err) = app.ports.error {
        card_view = card_view.child(
            div()
                .text_size(crate::ui::tokens::CAPTION)
                .text_color(cx.theme().danger)
                .child(err.message()),
        );
    }
    card_view
}

/// Confirmation overlay rendered by the coordinator after the page.
pub(in crate::ui) fn render_confirmation(
    app: &ProxyFilterApp,
    cx: &Context<ProxyFilterApp>,
) -> Option<Stateful<Div>> {
    confirm::render_confirmation(app, cx)
        .or_else(|| account::render(app, cx))
        .or_else(|| forwards::render_confirm(app, cx))
}
