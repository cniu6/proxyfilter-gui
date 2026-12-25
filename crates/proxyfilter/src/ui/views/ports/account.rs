//! The account dialog of one port: set or remove its password, or take over
//! an account another port already uses. Also the small dialog that changes
//! where the main port listens.
use super::auth::AuthDraft;
use super::reuse::{port_name, reuse_picker};
use crate::i18n::ports as tr;
use crate::ui::components::hint;
use crate::ui::widgets::control::{self, ControlExt};
use crate::ui::widgets::resizable::{self, Spec};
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

const SPEC: Spec = Spec::small("port-account", 440.);

/// Which dialog is open over the ports page.
pub(in crate::ui) enum PortDialog {
    Account(AccountDraft),
    MainAddress,
}

pub(in crate::ui) struct AccountDraft {
    /// Port id; `None` is the main port.
    target: Option<String>,
    pub(in crate::ui) auth: Option<AuthDraft>,
    /// Also change the other ports that sign in with the old account.
    apply_all: bool,
}

pub(super) fn open_account(
    app: &mut ProxyFilterApp,
    target: Option<String>,
    window: &mut Window,
    cx: &mut Context<ProxyFilterApp>,
) {
    let saved = app
        .core
        .config
        .read()
        .listener_auth(target.as_deref())
        .cloned();
    // Without a password yet the dialog is there to set one.
    let auth = Some(AuthDraft::new(saved.as_ref(), window, cx));
    app.ports.dialog = Some(PortDialog::Account(AccountDraft {
        target,
        auth,
        apply_all: true,
    }));
    cx.notify();
}

pub(super) fn open_main_address(
    app: &mut ProxyFilterApp,
    window: &mut Window,
    cx: &mut Context<ProxyFilterApp>,
) {
    let saved = app.core.config.read().mixed_listen_addr.clone();
    app.listener.set_text(saved, window, cx);
    app.ports.dialog = Some(PortDialog::MainAddress);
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
        PortDialog::MainAddress => (
            tr::main_port_title().to_owned(),
            v_flex()
                .gap_1()
                .child(hint(tr::field_listen(), cx))
                .child(control::input(&app.listener.entity(), tr::field_listen())),
            save_address(cx),
        ),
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
            let target = draft.target.clone();
            let auth = draft.auth.as_ref().map(|auth| auth.value(cx));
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
            let address = app.listener.text(cx).trim().to_owned();
            app.change_config(
                tr::saved(),
                window,
                cx,
                move |cfg| cfg.mixed_listen_addr = address,
                close_when_saved,
            );
        }))
}

fn close_when_saved(app: &mut ProxyFilterApp, ok: bool, _: &mut Context<ProxyFilterApp>) {
    if ok {
        app.ports.dialog = None;
    }
}
