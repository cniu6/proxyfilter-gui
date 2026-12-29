//! The account dialog of one port: set or remove its password, or take over
//! an account another port already uses. Also the small dialog that changes
//! where the main port listens.
use super::auth::AuthDraft;
use super::reuse::{port_name, reuse_picker};
use crate::i18n::ports as tr;
use crate::ui::components::hint;
use crate::ui::widgets::control::ControlExt;
use crate::ui::widgets::resizable::{self, Spec};
use crate::ui::widgets::suggest::{self, listen_suggestions};
use crate::ui::ProxyFilterApp;
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex,
    switch::Switch,
    theme::ActiveTheme,
    v_flex, StyledExt,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfilter_core::AppConfig;
use std::rc::Rc;

const SPEC: Spec = Spec::small("port-account", 440.);

/// Which dialog is open over the ports page.
pub(in crate::ui) enum PortDialog {
    Account(AccountDraft),
    MainAddress(MainAddressDraft),
}

pub(in crate::ui) struct AccountDraft {
    /// Port id; `None` is the main port.
    target: Option<String>,
    pub(in crate::ui) auth: Option<AuthDraft>,
    /// Also change the other ports that sign in with the old account.
    apply_all: bool,
    revision: u64,
}

pub(in crate::ui) struct MainAddressDraft {
    pub(in crate::ui) field: crate::ui::fields::Field,
    revision: u64,
}

pub(super) fn open_account(
    app: &mut ProxyFilterApp,
    target: Option<String>,
    window: &mut Window,
    cx: &mut Context<ProxyFilterApp>,
) {
    let (revision, cfg) = app.core.config_snapshot();
    let saved = cfg.listener_auth(target.as_deref()).cloned();
    // Without a password yet the dialog is there to set one.
    let auth = Some(AuthDraft::new(saved.as_ref(), window, cx));
    app.ports.dialog = Some(PortDialog::Account(AccountDraft {
        target,
        auth,
        apply_all: true,
        revision,
    }));
    cx.notify();
}

pub(super) fn open_main_address(
    app: &mut ProxyFilterApp,
    window: &mut Window,
    cx: &mut Context<ProxyFilterApp>,
) {
    let (revision, cfg) = app.core.config_snapshot();
    let field = crate::ui::fields::Field::new_no_space(
        cfg.mixed_listen_addr,
        crate::i18n::common::listener_placeholder,
        window,
        cx,
    );
    app.ports.dialog = Some(PortDialog::MainAddress(MainAddressDraft {
        field,
        revision,
    }));
    cx.notify();
}

pub(super) fn render(app: &ProxyFilterApp, cx: &Context<ProxyFilterApp>) -> Option<Stateful<Div>> {
    let (title, body, save) = match app.ports.dialog.as_ref()? {
        PortDialog::Account(draft) => {
            let cfg = app.core.config.read();
            let name = port_name(&cfg, draft.target.as_deref());
            (
                tr::account_title(name),
                account_body(draft, &cfg, cx),
                save_account(cx),
            )
        }
        PortDialog::MainAddress(draft) => {
            let used_addrs = Rc::new({
                let cfg = app.core.config.read();
                let mut used: Vec<String> = cfg
                    .proxy_ports
                    .iter()
                    .flat_map(|p| p.addresses().into_iter().map(|a| a.to_string()))
                    .collect();
                used.extend(cfg.port_forwards.iter().map(|f| f.listen_addr.clone()));
                used
            });
            (
                tr::main_port_title().to_owned(),
                v_flex().gap_1().child(hint(tr::field_listen(), cx)).child(
                    suggest::SuggestInput::input(
                        &draft.field.entity(),
                        tr::field_listen(),
                        move |query, typed| {
                            listen_suggestions(query, typed, false, None, &used_addrs, &[])
                        },
                    )
                    .common_heading(crate::i18n::common::suggest_common_listens())
                    .min_popup_width(px(260.)),
                ),
                save_address(cx),
            )
        }
    };
    let theme = cx.theme();
    let card = v_flex()
        .id("port-dialog-card")
        .gap_3()
        .p_4()
        .rounded(crate::ui::tokens::CARD_RADIUS)
        .bg(theme.secondary)
        .border_1()
        .border_color(theme.border)
        .on_mouse_down(MouseButton::Left, crate::ui::shell::overlay::keep_focus(cx))
        .child(
            div()
                .flex_shrink_0()
                .text_size(crate::ui::tokens::SECTION_TITLE)
                .font_semibold()
                .child(title.clone()),
        )
        .child(
            div()
                .id("port-dialog-body")
                .flex_auto()
                .min_h_0()
                .overflow_y_scroll()
                .child(body),
        )
        .child(
            h_flex()
                .flex_shrink_0()
                .justify_end()
                .gap_2()
                .child(
                    Button::new("port-dialog-cancel")
                        .text_label(crate::i18n::common::cancel())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.ports.dialog = None;
                            cx.notify();
                        })),
                )
                .child(save),
        );
    let card = resizable::dialog(app, SPEC, card, cx);
    Some(
        div()
            .id("port-dialog-backdrop")
            .role(Role::Dialog)
            .aria_label(title)
            .occlude()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(hsla(0., 0., 0., 0.52))
            .child(card),
    )
}

fn switch_row(id: &'static str, label: impl Into<SharedString>, switch: Switch) -> Stateful<Div> {
    let label: SharedString = label.into();
    h_flex()
        .id(id)
        .items_center()
        .justify_between()
        .gap_3()
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_size(crate::ui::tokens::BODY)
                .child(label.clone()),
        )
        .child(switch.accessibility_label(label))
}

fn account_body(draft: &AccountDraft, cfg: &AppConfig, cx: &Context<ProxyFilterApp>) -> Div {
    let target = draft.target.as_deref();
    let mut body = v_flex()
        .gap_2()
        .child(switch_row(
            "port-account-required",
            tr::auth_title(),
            Switch::new("port-account-switch")
                .checked(draft.auth.is_some())
                .on_change(cx.listener(|this, on: &bool, window, cx| {
                    let auth = on.then(|| AuthDraft::new(None, window, cx));
                    if let Some(PortDialog::Account(draft)) = &mut this.ports.dialog {
                        draft.auth = auth;
                    }
                    cx.notify();
                })),
        ))
        .child(hint(tr::auth_note(), cx));
    let Some(auth) = &draft.auth else {
        return body;
    };
    body = body.child(auth.render(cx));
    let picker = reuse_picker(
        "port-account-reuse",
        cfg,
        target,
        cx,
        |app, account, window, cx| {
            if let Some(PortDialog::Account(draft)) = &app.ports.dialog {
                if let Some(auth) = &draft.auth {
                    auth.fill(&account, window, cx);
                }
            }
        },
    );
    body = body.children(picker);

    let others = cfg.sharing_account(target).len();
    body.when(others > 0, |body| {
        body.child(switch_row(
            "port-account-everyone",
            tr::account_apply_all(others),
            Switch::new("port-account-everyone-switch")
                .checked(draft.apply_all)
                .on_change(cx.listener(|this, on: &bool, _, cx| {
                    if let Some(PortDialog::Account(draft)) = &mut this.ports.dialog {
                        draft.apply_all = *on;
                    }
                    cx.notify();
                })),
        ))
    })
}

fn save_account(cx: &Context<ProxyFilterApp>) -> Button {
    Button::new("port-account-save")
        .primary()
        .text_label(tr::save())
        .on_click(cx.listener(|app, _, window, cx| {
            let Some(PortDialog::Account(draft)) = &app.ports.dialog else {
                return;
            };
            if !account_revision_fresh(draft.revision, app.core.config_revision()) {
                app.error(crate::i18n::runtime::stale());
                cx.notify();
                return;
            }
            let target = draft.target.clone();
            let auth = draft.auth.as_ref().map(|auth| auth.value(cx));
            if auth.as_ref().is_some_and(|a| a.validate().is_err()) {
                app.error(crate::i18n::problem::port_auth());
                cx.notify();
                return;
            }
            let everyone = draft.apply_all;
            app.change_config(
                tr::saved(),
                window,
                cx,
                move |cfg| cfg.set_listener_auth(target.as_deref(), auth, everyone),
                close_when_saved,
            );
        }))
}

fn save_address(cx: &Context<ProxyFilterApp>) -> Button {
    Button::new("main-port-save")
        .primary()
        .text_label(tr::save())
        .on_click(cx.listener(|app, _, window, cx| {
            let Some(PortDialog::MainAddress(draft)) = &app.ports.dialog else {
                return;
            };
            let Some(edit) = draft.field.checked_edit(window, cx) else {
                app.problem(
                    &crate::problem::Problem::new(crate::i18n::engines::finish_input, "PF4002")
                        .into(),
                );
                cx.notify();
                return;
            };
            let (revision, mut candidate) = app.core.config_snapshot();
            if !account_revision_fresh(draft.revision, revision) {
                app.error(crate::i18n::runtime::stale());
                cx.notify();
                return;
            }
            let next = edit.raw.trim().to_owned();
            if next == candidate.mixed_listen_addr {
                app.ports.dialog = None;
                app.message(crate::i18n::engines::no_change());
                cx.notify();
                return;
            }
            candidate.mixed_listen_addr = next.clone();
            if let Err(err) = candidate.validate() {
                app.problem(&err);
                cx.notify();
                return;
            }
            app.listener.set_text(next, window, cx);
            app.ports.dialog = None;
            crate::ui::views::engines::check_rebind(app, window, cx);
        }))
}

fn close_when_saved(app: &mut ProxyFilterApp, ok: bool, _: &mut Context<ProxyFilterApp>) {
    if ok {
        app.ports.dialog = None;
    }
}

fn account_revision_fresh(opened_revision: u64, current_revision: u64) -> bool {
    opened_revision == current_revision
}

#[cfg(test)]
mod tests {
    use super::account_revision_fresh;

    #[test]
    fn repro_stale_revision_blocks_account_save() {
        assert!(account_revision_fresh(7, 7));
        assert!(!account_revision_fresh(7, 8));
    }
}
