//! Two-step confirmations for bulk, start and client-source changes.
use super::editor;
use super::Pending;
use crate::i18n::ports as tr;
use crate::ui::widgets::control::ControlExt;
use crate::ui::widgets::prose::prose;
use crate::ui::ProxyFilterApp;
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex,
    theme::ActiveTheme,
    v_flex, StyledExt,
};
use gpui_kit::*;

pub(in crate::ui) fn render_confirmation(
    app: &ProxyFilterApp,
    cx: &Context<ProxyFilterApp>,
) -> Option<Stateful<Div>> {
    let pending = app.ports.pending.as_ref()?;
    // Never offer a confirm for an expired or altered source list.
    let (revision, cfg) = app.core.config_snapshot();
    if !pending.matches(&cfg, revision) {
        return None;
    }
    let (title, message) = match pending {
        Pending::Delete { ids, .. } => (
            tr::confirm_delete_title().to_owned(),
            tr::confirm_delete_msg(ids.len()),
        ),
        Pending::Stop { ids, .. } => (
            tr::confirm_stop_title().to_owned(),
            tr::confirm_stop_msg(ids.len()),
        ),
        Pending::Start { ids, .. } => (
            tr::confirm_start_title().to_owned(),
            tr::confirm_start_msg(ids.len()),
        ),
        Pending::Review {
            candidate,
            old_sources,
            ..
        } => {
            let sources = candidate.allowed_clients.join(", ");
            if let Some(old) = old_sources {
                (
                    tr::confirm_source_title().to_owned(),
                    tr::confirm_source_msg(old, sources),
                )
            } else {
                (
                    tr::confirm_nonloopback_title().to_owned(),
                    format!(
                        "{}\n{} · {}\n{}",
                        tr::confirm_nonloopback_msg(),
                        candidate.name,
                        candidate.listen_addr,
                        sources
                    ),
                )
            }
        }
    };
    let theme = cx.theme();
    Some(
        div()
            .id("ports-confirm-backdrop")
            .role(Role::AlertDialog)
            .aria_label(title.clone())
            .occlude()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(hsla(0., 0., 0., 0.52))
            .child(
                v_flex()
                    .gap_3()
                    .p_4()
                    .max_w(px(460.))
                    .rounded(crate::ui::tokens::CARD_RADIUS)
                    .bg(theme.secondary)
                    .border_1()
                    .border_color(theme.border)
                    .child(
                        div()
                            .text_size(crate::ui::tokens::SECTION_TITLE)
                            .font_semibold()
                            .child(title),
                    )
                    .child(
                        div()
                            .id("ports-confirm-message")
                            .role(Role::Label)
                            .aria_value(message.clone())
                            .max_h(px(200.))
                            .overflow_y_scroll()
                            .text_size(crate::ui::tokens::BODY)
                            .child(prose(message)),
                    )
                    .child(
                        h_flex()
                            .justify_end()
                            .gap_2()
                            .child(
                                Button::new("ports-confirm-no")
                                    .text_label(tr::confirm_no())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.ports.pending = None;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("ports-confirm-yes")
                                    .danger()
                                    .text_label(tr::confirm_yes())
                                    .on_click(
                                        cx.listener(|this, _, window, cx| {
                                            confirm(this, window, cx)
                                        }),
                                    ),
                            ),
                    ),
            ),
    )
}

fn confirm(this: &mut ProxyFilterApp, window: &mut Window, cx: &mut Context<ProxyFilterApp>) {
    let Some(pending) = this.ports.pending.take() else {
        return;
    };
    let (revision, mut cfg) = this.core.config_snapshot();
    // Re-check at click time: a stale or replaced source list never commits.
    if !pending.matches(&cfg, revision) {
        cx.notify();
        return;
    }
    match pending {
        Pending::Delete { ids, .. } => {
            cfg.proxy_ports.retain(|p| !ids.contains(&p.id));
            this.change_config(
                tr::deleted(),
                window,
                cx,
                move |c| c.proxy_ports = cfg.proxy_ports.clone(),
                move |app, ok, _| {
                    if ok {
                        app.ports.selected.retain(|id| !ids.contains(id));
                    }
                },
            );
        }
        Pending::Stop { ids, .. } => {
            for port in &mut cfg.proxy_ports {
                if ids.contains(&port.id) {
                    port.enabled = false;
                }
            }
            this.change_config(
                tr::stopped_msg(),
                window,
                cx,
                move |c| c.proxy_ports = cfg.proxy_ports.clone(),
                move |app, ok, _| {
                    if ok {
                        app.ports.selected.retain(|id| !ids.contains(id));
                    }
                },
            );
        }
        Pending::Start { ids, .. } => {
            for port in &mut cfg.proxy_ports {
                if ids.contains(&port.id) {
                    port.enabled = true;
                }
            }
            this.change_config(
                tr::started(),
                window,
                cx,
                move |c| c.proxy_ports = cfg.proxy_ports.clone(),
                move |app, ok, _| {
                    if ok {
                        app.ports.selected.retain(|id| !ids.contains(id));
                    }
                },
            );
        }
        Pending::Review {
            candidate,
            creating,
            old_sources,
            ..
        } => {
            let Some(draft) = this.ports.draft.as_mut() else {
                return;
            };
            let nics = this.ports.nics.as_deref().unwrap_or_default();
            let Some(clients) = draft.check(&cfg, nics, cx) else {
                cx.notify();
                return;
            };
            let mut value = draft.value(cx);
            value.allowed_clients = clients;
            if value != *candidate
                || draft.editing_id.is_none() != creating
                || draft.revision != revision
            {
                draft.error = Some(super::validate::Invalid::Stale);
                cx.notify();
                return;
            }
            if old_sources.is_some() {
                value.enabled = false;
            }
            let editing = draft.editing_id.clone();
            editor::commit(this, value, editing, window, cx);
        }
    }
    cx.notify();
}
