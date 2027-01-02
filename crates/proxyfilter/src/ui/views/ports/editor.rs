//! Draft editor: fields, adapter/address pickers, validation and commit.
use super::auth::AuthDraft;
use super::listens;
use super::validate;
use super::{model, Draft, Pending, RouteChoice};
use crate::i18n::ports as tr;
use crate::ui::components::hint;
use crate::ui::widgets::control::{self, ControlExt};
use crate::ui::widgets::suggest::{self, listen_suggestions, LocalNicAddr};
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
use std::rc::Rc;

pub(super) mod pickers;
use pickers::{listen_grid, outbound_grid, route_picker};
pub(in crate::ui) fn render(
    app: &ProxyFilterApp,
    draft: &Draft,
    cfg: &AppConfig,
    cx: &Context<ProxyFilterApp>,
) -> Div {
    let theme = cx.theme();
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
                        .flex_wrap()
                        .justify_between()
                        .gap_2()
                        .child(control::refresh_button(
                            "ports-editor-refresh-nics-spin",
                            Button::new("ports-editor-refresh-nics")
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

    let nic_addrs = Rc::new(LocalNicAddr::from_nics(&nics));
    let used_addrs = Rc::new({
        let mut used: Vec<String> = cfg
            .proxy_ports
            .iter()
            .filter(|p| draft.editing_id.as_deref() != Some(p.id.as_str()))
            .flat_map(|p| p.addresses().into_iter().map(|a| a.to_string()))
            .collect();
        used.extend(cfg.port_forwards.iter().map(|f| f.listen_addr.clone()));
        if let Some(primary) = validate::primary_mixed_addr(cfg) {
            used.push(primary.to_string());
        }
        used
    });
    let suggested_next = draft
        .editing_id
        .is_none()
        .then(|| model::suggest_address(cfg, "127.0.0.1:8765"));
    let entity = cx.entity().downgrade();
    form = form
        .child(
            v_flex()
                .gap_1()
                .child(hint(tr::field_name(), cx))
                .child(control::input(
                    &draft.name_field().entity(),
                    tr::field_name(),
                )),
        )
        .child(
            v_flex().gap_1().child(hint(tr::field_listen(), cx)).child(
                suggest::SuggestInput::input(
                    &draft.listen_field().entity(),
                    tr::field_listen(),
                    move |query, typed| {
                        listen_suggestions(
                            query,
                            typed,
                            true,
                            suggested_next.as_deref(),
                            &used_addrs,
                            &nic_addrs,
                        )
                    },
                )
                .common_heading(crate::i18n::common::suggest_common_listens())
                .min_popup_width(px(280.))
                .on_pick(move |item, window, cx| {
                    let nic_id = item.paired_nic_id.clone();
                    let picked = item.value.clone();
                    let _ = entity.update(cx, |this, cx| {
                        let Some(d) = &mut this.ports.draft else {
                            return;
                        };
                        if let Some(id) = nic_id {
                            d.listen_nic_id = Some(id);
                        } else if validate::parse_listen(&picked)
                            .is_some_and(|(ip, _)| ip.is_loopback())
                            && d.more_listen.is_empty()
                        {
                            d.listen_nic_id = None;
                            if !d.clients_field().text(cx).is_empty() {
                                d.clients_field().set_text("", window, cx);
                            }
                        }
                        cx.notify();
                    });
                }),
            ),
        );

    // Listen adapter: pick a concrete address, auto-filling the listen field.
    let loaded = app.ports.nics.is_some();
    form = form.child(
        v_flex()
            .gap_1()
            .child(hint(tr::field_listen_address(), cx))
            .child(listen_grid(draft, &nics, loaded, cx)),
    );

    if draft.reaches_network() || !draft.clients_field().text(cx).is_empty() {
        form = form
            .child(draft.clients_field().render(tr::field_clients(), cx))
            .child(hint(tr::source_warning(), cx));
    }
    // Route picker uses a typed choice, not magic strings.
    form = form.child(
        v_flex()
            .gap_1()
            .child(hint(tr::field_route(), cx))
            .child(route_picker(app, draft, cx))
            .child(hint(tr::route_help(), cx)),
    );

    // Outbound adapter: independent from routing rules.
    form = form.child(
        v_flex()
            .gap_1()
            .child(hint(tr::field_outbound_address(), cx))
            .child(outbound_grid(draft, &nics, loaded, cx)),
    );

    // Which client protocols the port accepts.
    let trigger = control::picker("ports-editor-type")
        .icon(super::kind::icon(draft.protocol))
        .text_label(super::kind::label(draft.protocol));
    form = form.child(
        v_flex()
            .gap_1()
            .child(hint(tr::type_title(), cx))
            .child(h_flex().child(super::kind::menu(
                trigger,
                draft.protocol,
                cx,
                |app, protocol, _, cx| {
                    if let Some(draft) = &mut app.ports.draft {
                        draft.protocol = protocol;
                    }
                    cx.notify();
                },
            ))),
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
    // Offered even while the switch is off: picking an account turns it on.
    form = form.children(super::reuse::reuse_picker(
        "ports-editor-reuse",
        cfg,
        Some(&draft.original.id),
        cx,
        |app, account, window, cx| {
            if let Some(draft) = &mut app.ports.draft {
                draft
                    .auth
                    .get_or_insert_with(|| AuthDraft::new(None, window, cx))
                    .fill(&account, window, cx);
            }
        },
    ));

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
    if draft.reaches_network() {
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
                && listens::sources_changed(old, &value)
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
