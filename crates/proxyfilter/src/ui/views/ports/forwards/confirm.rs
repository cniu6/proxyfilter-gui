//! Confirmation dialogs for deleting, enabling, or reconfiguring port forwards.
use super::editor;
use crate::i18n::{common, ports as tr};
use crate::ui::shell::overlay::keep_focus;
use crate::ui::tokens::{BODY, CARD_RADIUS, SECTION_TITLE};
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
use gpui_kit::*;
use proxyfilter_core::{AppConfig, PortForward};

/// Pending port-forward confirmation bound to a config revision.
#[derive(Clone, PartialEq, Eq)]
pub(in crate::ui) enum ForwardConfirm {
    Delete {
        id: String,
        name: String,
        revision: u64,
    },
    Enable {
        id: String,
        name: String,
        listen_addr: String,
        clients: String,
        revision: u64,
    },
    Review {
        revision: u64,
        creating: bool,
        candidate: Box<PortForward>,
        old_sources: Option<String>,
    },
}

impl ForwardConfirm {
    fn matches(&self, cfg: &AppConfig, current_revision: u64) -> bool {
        let expected = match self {
            Self::Delete { revision, .. }
            | Self::Enable { revision, .. }
            | Self::Review { revision, .. } => *revision,
        };
        if expected != current_revision {
            return false;
        }
        match self {
            Self::Delete { id, .. } | Self::Enable { id, .. } => {
                cfg.port_forwards.iter().any(|f| f.id == *id)
            }
            Self::Review {
                candidate,
                creating,
                ..
            } => cfg.port_forwards.iter().any(|f| f.id == candidate.id) != *creating,
        }
    }
}

/// Renders the centered confirmation dialog for the active port-forward action.
pub(super) fn render(app: &ProxyFilterApp, cx: &Context<ProxyFilterApp>) -> Option<Stateful<Div>> {
    let pending = app.ports.forward_confirm.as_ref()?;
    let (revision, cfg) = app.core.config_snapshot();
    if !pending.matches(&cfg, revision) {
        return None;
    }
    let (title, body, confirm_label, confirm_icon) = match pending {
        ForwardConfirm::Delete { name, .. } => (
            tr::fwd_confirm_delete_title().to_owned(),
            tr::fwd_confirm_delete_msg(name),
            tr::delete(),
            AssetIcon::Trash,
        ),
        ForwardConfirm::Enable {
            name,
            listen_addr,
            clients,
            ..
        } => (
            tr::confirm_nonloopback_title().to_owned(),
            format!(
                "{}\n{name} · {listen_addr}\n{clients}",
                tr::fwd_nonloopback_msg()
            ),
            tr::confirm_yes(),
            AssetIcon::Check,
        ),
        ForwardConfirm::Review {
            candidate,
            old_sources,
            ..
        } => {
            let sources = candidate.allowed_clients.join(", ");
            if let Some(old) = old_sources {
                (
                    tr::confirm_source_title().to_owned(),
                    tr::confirm_source_msg(old, sources),
                    tr::confirm_yes(),
                    AssetIcon::Check,
                )
            } else {
                (
                    tr::confirm_nonloopback_title().to_owned(),
                    format!(
                        "{}\n{} · {}\n{sources}",
                        tr::fwd_nonloopback_msg(),
                        candidate.name,
                        candidate.listen_addr
                    ),
                    tr::confirm_yes(),
                    AssetIcon::Check,
                )
            }
        }
    };
    let theme = cx.theme();
    let yes = Button::new("forward-confirm-yes")
        .danger()
        .icon(confirm_icon)
        .text_label(confirm_label)
        .on_click(cx.listener(|this, _, window, cx| apply(this, window, cx)));
    let card_view = v_flex()
        .id("forward-confirm-card")
        .w(px(440.))
        .gap_3()
        .p_5()
        .rounded(CARD_RADIUS)
        .bg(theme.popover)
        .border_1()
        .border_color(theme.border)
        .on_mouse_down(MouseButton::Left, keep_focus(cx))
        .child(
            div()
                .text_size(SECTION_TITLE)
                .font_semibold()
                .child(title.clone()),
        )
        .child(div().text_size(BODY).child(prose(body)))
        .child(
            h_flex()
                .justify_end()
                .gap_2()
                .child(
                    Button::new("forward-confirm-cancel")
                        .text_label(common::cancel())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.ports.forward_confirm = None;
                            cx.notify();
                        })),
                )
                .child(yes),
        );
    Some(
        div()
            .id("forward-confirm-backdrop")
            .role(Role::AlertDialog)
            .aria_label(title)
            .occlude()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(black().opacity(0.45))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.ports.forward_confirm = None;
                    cx.notify();
                }),
            )
            .child(card_view),
    )
}

fn apply(this: &mut ProxyFilterApp, window: &mut Window, cx: &mut Context<ProxyFilterApp>) {
    let Some(pending) = this.ports.forward_confirm.take() else {
        return;
    };
    let (revision, cfg) = this.core.config_snapshot();
    if !pending.matches(&cfg, revision) {
        this.warn(crate::i18n::runtime::stale());
        cx.notify();
        return;
    }
    match pending {
        ForwardConfirm::Delete { id, .. } => {
            this.change_config(
                tr::fwd_deleted(),
                window,
                cx,
                move |cfg| {
                    cfg.port_forwards.retain(|f| f.id != id);
                },
                |_, _, _| {},
            );
        }
        ForwardConfirm::Enable { id, .. } => {
            this.change_config(
                tr::started(),
                window,
                cx,
                move |cfg| {
                    if let Some(entry) = cfg.port_forwards.iter_mut().find(|f| f.id == id) {
                        entry.enabled = true;
                    }
                },
                |_, _, _| {},
            );
        }
        ForwardConfirm::Review {
            candidate,
            creating,
            old_sources,
            ..
        } => {
            let Some(draft) = this.ports.forward_draft.as_mut() else {
                return;
            };
            let nics = this.ports.nics.clone().unwrap_or_default();
            let mut value = match draft.build(&cfg, &nics, cx) {
                Ok(val) => val,
                Err(err) => {
                    draft.error = Some(err);
                    cx.notify();
                    return;
                }
            };
            if value != *candidate
                || draft.editing_id.is_none() != creating
                || draft.revision != revision
            {
                draft.error = Some(crate::i18n::runtime::stale());
                cx.notify();
                return;
            }
            if old_sources.is_some() {
                value.enabled = false;
            }
            let editing_id = draft.editing_id.clone();
            editor::commit(this, value, editing_id, window, cx);
        }
    }
    cx.notify();
}
