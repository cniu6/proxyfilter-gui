//! Draft editor: fields, adapter/address pickers, validation and commit.
use super::auth::AuthDraft;
use super::validate;
use super::{model, Draft, Pending, RouteChoice};
use crate::i18n::ports as tr;
use crate::ui::components::hint;
use crate::ui::widgets::control::{self, ControlExt};
use crate::ui::ProxyFilterApp;
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex,
    switch::Switch,
    theme::ActiveTheme,
    v_flex, Disableable, StyledExt,
};
use gpui_kit::*;
use proxyfilter_core::{AppConfig, NetworkInterfaceInfo, ProxyPort};

mod pickers;
use pickers::{address_choices, address_picker, route_picker};
pub(in crate::ui) fn render(
    app: &ProxyFilterApp,
    draft: &Draft,
    cfg: &AppConfig,
    cx: &Context<ProxyFilterApp>,
) -> Div {
    let theme = cx.theme();
    let entity = cx.entity().downgrade();
    let nics = app.ports.nics.clone().unwrap_or_default();
    let mut form = v_flex()
        .gap_2()
        .p_3()
        .rounded(crate::ui::tokens::CARD_RADIUS)
        .bg(theme.secondary)
        .border_1()
        .border_color(theme.border)
        .child(
            h_flex()
                .w_full()
                .justify_between()
                .items_center()
                .gap_2()
                .flex_wrap()
                .child(
                    div()
                        .text_size(crate::ui::tokens::SECTION_TITLE)
                        .font_semibold()
                        .child(if draft.editing_id.is_some() {
                            tr::editor_edit()
                        } else {
                            tr::editor_new()
                        }),
                )
                .child(
                    h_flex()
                        .justify_between()
                        .gap_2()
                        .child(control::refresh_button(
                            "ports-editor-refresh-nics-spin",
                            Button::new("ports-editor-refresh-nics")
                                .dense()
                                .icon(AssetIcon::RefreshCw)
                                .text_label(if app.ports.refreshing {
                                    tr::nic_refreshing()
                                } else {
                                    tr::refresh_nics()
                                })
                                .disabled(app.ports.refreshing),
                            cx.listener(|this, _, window, cx| {
                                model::spawn_nic_refresh(&mut this.ports, window, cx);
                            }),
                            AssetIcon::RefreshCw,
                            app.ports.refreshing,
                            cx,
                        ))
                        .child(
                            h_flex()
                                .gap_2()
                                .child(
                                    Button::new("ports-editor-cancel")
                                        .text_label(crate::i18n::common::cancel())
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.ports.draft = None;
                                            this.ports.error = None;
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    Button::new("ports-editor-save")
                                        .primary()
                                        .text_label(tr::save())
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            save(this, window, cx)
                                        })),
                                ),
                        ),
                ),
        );

    for (label, field) in [
        (tr::field_name(), draft.name_field()),
        (tr::field_listen(), draft.listen_field()),
    ] {
        form = form.child(
            v_flex()
                .gap_1()
                .child(hint(label, cx))
                .child(control::input(&field.entity(), label)),
        );
    }

    // Listen adapter: pick a concrete address, auto-filling the listen field.
    let listen_choices = address_choices(&nics, false);
    form = form.child(
        v_flex()
            .gap_1()
            .child(hint(tr::field_listen_address(), cx))
            .child(address_picker(
                "ports-listen-address",
                &listen_choices,
                draft.listen_nic_id.as_deref(),
                validate::parse_listen(&draft.listen_field().text(cx))
                    .map(|(ip, _)| ip.to_string())
                    .as_deref(),
                false,
                &entity,
            ))
            .child(crate::ui::widgets::control::refresh_button(
                "ports-reset-loopback-spin",
                Button::new("ports-reset-loopback")
                    .dense()
                    .icon(AssetIcon::RefreshCw)
                    .text_label(tr::reset_loopback()),
                cx.listener(|this, _, window, cx| {
                    if let Some(draft) = &mut this.ports.draft {
                        draft.listen_nic_id = None;
                        draft.set_listen_ip("127.0.0.1", window, cx);
                    }
                    cx.notify();
                }),
                AssetIcon::RefreshCw,
                false,
                cx,
            )),
    );

    if draft.listen_nic_id.is_some() || !draft.clients_field().text(cx).is_empty() {
        form = form
            .child(draft.clients_field().render(tr::field_clients(), cx))
            .child(hint(tr::source_warning(), cx));
    }
    // Route picker uses a typed choice, not magic strings.
    form = form.child(
        v_flex()
            .gap_1()
            .child(hint(tr::field_route(), cx))
            .child(route_picker(draft, cfg, &entity)),
    );

    // Outbound adapter: independent from routing rules.
    let outbound_choices = address_choices(&nics, true);
    form = form.child(
        v_flex()
            .gap_1()
            .child(hint(tr::field_outbound_address(), cx))
            .child(address_picker(
                "ports-outbound-address",
                &outbound_choices,
                draft.outbound_nic_id.as_deref(),
                None,
                true,
                &entity,
            )),
    );

    // Optional password; off by default.
    form = form.child(
        h_flex()
            .items_center()
            .justify_between()
            .gap_3()
            .child(
                v_flex()
                    .gap_0p5()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .text_size(crate::ui::tokens::BODY)
                            .child(tr::auth_title()),
                    )
                    .child(hint(tr::auth_note(), cx)),
            )
            .child(
                Switch::new("ports-password-switch")
                    .accessibility_label(tr::auth_title())
                    .checked(draft.auth.is_some())
                    .on_change(cx.listener(|this, on: &bool, window, cx| {
                        if let Some(draft) = &mut this.ports.draft {
                            draft.auth = on.then(|| AuthDraft::new(None, window, cx));
                        }
                        cx.notify();
                    })),
            ),
    );
    if let Some(auth) = &draft.auth {
        form = form.child(auth.render(cx));
    }

    form = form.child(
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
                            .text_size(crate::ui::tokens::BODY)
                            .child(tr::field_enabled()),
                    )
                    .child(hint(tr::enabled_warning(), cx)),
            )
            .child(
                Switch::new("ports-enabled-switch")
                    .accessibility_label(tr::field_enabled())
                    .tooltip(tr::enabled_warning())
                    .checked(draft.enabled)
                    .on_change(cx.listener(|this, enabled: &bool, _, cx| {
                        if let Some(draft) = &mut this.ports.draft {
                            draft.enabled = *enabled;
                        }
                        cx.notify();
                    })),
            ),
    );

    if let Some(err) = draft.error {
        form = form.child(
            div()
                .text_size(crate::ui::tokens::CAPTION)
                .text_color(theme.danger)
                .child(err.message()),
        );
    }
    if matches!(&draft.route, RouteChoice::Proxy(_)) {
        form = form.child(hint(tr::fixed_proxy_no_fallback(), cx));
    }
    if draft.outbound_nic_id.is_some() {
        form = form.child(hint(tr::outbound_overrides(), cx));
    }
    if draft.listen_nic_id.is_some() {
        form = form.child(hint(tr::source_change_requires_stop(), cx));
    }

    form
}

pub(in crate::ui) fn save(
    this: &mut ProxyFilterApp,
    window: &mut Window,
    cx: &mut Context<ProxyFilterApp>,
) {
    let Some(draft) = this.ports.draft.as_mut() else {
        return;
    };
    let (revision, cfg) = this.core.config_snapshot();
    if revision != draft.revision {
        draft.error = Some(validate::Invalid::Stale);
        cx.notify();
        return;
    }
    let nics = this.ports.nics.clone().unwrap_or_default();
    let Some(clients) = draft.check(&cfg, &nics, cx) else {
        cx.notify();
        return;
    };
    let mut value = draft.value(cx);
    value.allowed_clients = clients;
    let editing_id = draft.editing_id.clone();
    let old_sources = cfg
        .proxy_ports
        .iter()
        .find(|p| p.id == value.id)
        .filter(|old| {
            this.core.port_stats(&old.id).running
                && !old.allowed_clients.is_empty()
                && (old.allowed_clients != value.allowed_clients
                    || old.listen_nic_id != value.listen_nic_id)
        })
        .map(|old| old.allowed_clients.join(", "));
    if old_sources.is_some() || (value.enabled && model::needs_nonloopback_confirmation(&value)) {
        this.ports.pending = Some(Pending::Review {
            revision,
            creating: editing_id.is_none(),
            candidate: Box::new(value),
            old_sources,
        });
        cx.notify();
        return;
    }
    commit(this, value, editing_id, window, cx);
}

pub(in crate::ui) fn commit(
    this: &mut ProxyFilterApp,
    value: ProxyPort,
    editing_id: Option<String>,
    window: &mut Window,
    cx: &mut Context<ProxyFilterApp>,
) {
    this.change_config(
        tr::saved(),
        window,
        cx,
        move |cfg| {
            if let Some(id) = editing_id {
                if let Some(existing) = cfg.proxy_ports.iter_mut().find(|p| p.id == id) {
                    *existing = value;
                    return;
                }
            }
            cfg.proxy_ports.push(value);
        },
        |app, ok, _| {
            if ok {
                app.ports.draft = None;
                app.ports.error = None;
            }
        },
    );
}
