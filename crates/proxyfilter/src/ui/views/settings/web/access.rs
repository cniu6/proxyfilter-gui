//! What a browser needs to get in: the secret entry path and the password.

use super::{apply, explain, Renew, FIELD_WIDTH};
use crate::i18n::web as tr;
use crate::ui::components::setting_icon_row;
use crate::ui::fields::Field;
use crate::ui::widgets::control::{input, secret_input, ControlExt};
use crate::ui::ProxyFilterApp;
use crate::web::settings::WebSettings;
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::{button::Button, h_flex, Disableable};
use gpui_kit::*;

/// What is being typed; the saved values live in the core.
pub(super) struct AccessForm {
    entry: Field,
    password: Field,
    /// Asked for by the server when the browser is on another device.
    #[cfg(target_arch = "wasm32")]
    current: Field,
    error: Option<String>,
}

impl AccessForm {
    pub(super) fn new(
        saved: &WebSettings,
        window: &mut Window,
        cx: &mut Context<ProxyFilterApp>,
    ) -> Self {
        Self {
            entry: Field::new_no_space(saved.entry.clone(), tr::entry, window, cx),
            password: Field::new_secret("", tr::new_password, window, cx),
            #[cfg(target_arch = "wasm32")]
            current: Field::new_secret("", tr::current_password, window, cx),
            error: None,
        }
    }

    pub(super) fn refresh(&self, window: &mut Window, cx: &mut App) {
        self.entry.refresh(window, cx);
        self.password.refresh(window, cx);
        #[cfg(target_arch = "wasm32")]
        self.current.refresh(window, cx);
    }

    pub(super) fn entry(&self, cx: &App) -> String {
        self.entry.text(cx)
    }

    pub(super) fn set_entry(&self, entry: String, window: &mut Window, cx: &mut App) {
        self.entry.set_text(entry, window, cx);
    }

    /// The password the server asks to see before it takes a new one. The
    /// window of this computer needs none.
    fn current(&self, _cx: &App) -> Option<String> {
        #[cfg(target_arch = "wasm32")]
        return Some(self.current.raw_text(_cx));
        #[cfg(not(target_arch = "wasm32"))]
        None
    }

    fn clear_passwords(&self, window: &mut Window, cx: &mut App) {
        self.password.set_text("", window, cx);
        #[cfg(target_arch = "wasm32")]
        self.current.set_text("", window, cx);
    }
}

/// Save the typed password, off the UI thread.
fn set_password(app: &mut ProxyFilterApp, window: &mut Window, cx: &mut Context<ProxyFilterApp>) {
    if app.web_form.saving {
        return;
    }
    let new = app.web_form.access.password.raw_text(cx);
    // Saving nothing would remove the password; the button does not do that.
    if new.is_empty() {
        app.web_form.access.error = Some(tr::password_short().to_owned());
        cx.notify();
        return;
    }
    let current = app.web_form.access.current(cx);
    app.web_form.saving = true;
    app.web_form.access.error = None;
    let core = app.core.clone();
    let task = cx
        .background_executor()
        .spawn(async move { core.set_web_password(current, new) });
    cx.spawn_in(window, async move |weak, cx| {
        let result = task.await;
        let _ = weak.update_in(cx, |app, window, cx| {
            app.web_form.saving = false;
            match result {
                Ok(_) => {
                    app.web_form.access.clear_passwords(window, cx);
                    app.message(tr::password_saved());
                }
                Err(error) => app.web_form.access.error = Some(explain(&error)),
            }
            cx.notify();
        });
    })
    .detach();
    cx.notify();
}

pub(in super::super) fn entry_row(app: &ProxyFilterApp, cx: &mut Context<ProxyFilterApp>) -> Div {
    let saved = app.core.web_settings();
    let controls = h_flex()
        .flex_wrap()
        .justify_end()
        .gap_2()
        .child(
            div()
                .w(FIELD_WIDTH)
                .child(input(&app.web_form.access.entry.entity(), tr::entry())),
        )
        .child(
            Button::new("settings-web-new-entry")
                .icon(AssetIcon::RefreshCcw)
                .text_label(tr::new_entry())
                .disabled(app.web_form.saving || !saved.enabled)
                .on_click(cx.listener(|app, _, window, cx| {
                    apply(app, true, Renew::Entry, window, cx);
                })),
        );
    setting_icon_row(
        AssetIcon::Link,
        tr::entry(),
        tr::entry_summary(),
        controls,
        cx,
    )
}

pub(in super::super) fn password_row(
    app: &ProxyFilterApp,
    cx: &mut Context<ProxyFilterApp>,
) -> Div {
    let form = &app.web_form.access;
    let state = if app.core.web_settings().password.is_empty() {
        tr::no_password()
    } else {
        tr::password_is_set()
    };
    let mut lines = vec![tr::password_summary().to_owned(), state.to_owned()];
    lines.extend(form.error.clone());
    let controls = h_flex().flex_wrap().justify_end().gap_2();
    #[cfg(target_arch = "wasm32")]
    let controls = controls.child(
        div()
            .w(FIELD_WIDTH)
            .child(secret_input(&form.current.entity(), tr::current_password())),
    );
    let controls = controls
        .child(
            div()
                .w(FIELD_WIDTH)
                .child(secret_input(&form.password.entity(), tr::new_password())),
        )
        .child(
            Button::new("settings-web-set-password")
                .icon(AssetIcon::Lock)
                .text_label(tr::set_password())
                .disabled(app.web_form.saving)
                .on_click(cx.listener(|app, _, window, cx| set_password(app, window, cx))),
        );
    setting_icon_row(
        AssetIcon::Lock,
        tr::password(),
        lines.join("\n"),
        controls,
        cx,
    )
}
