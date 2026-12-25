//! Saved routing snapshots ("profiles") managed in a modal directly from Rules.
pub(in crate::ui) mod file_dialog;
mod import_report;
pub(in crate::ui) mod modal;
pub(in crate::ui) mod model;
pub(in crate::ui) mod ops;

pub(in crate::ui) use modal::ProfileModalState;
pub(in crate::ui) use model::{FormKind, ProfileForm};

use crate::i18n::profiles as tr;
use crate::ui::widgets::control::ControlExt;
use crate::ui::ProxyFilterApp;
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex,
    theme::ActiveTheme,
    v_flex,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

/// The single inline name form shared by the modal library strip and the
/// quick-bar save-as. Callers decide *when* it may appear; at most one
/// `profile_form` exists, so the button ids never collide.
pub(in crate::ui) fn name_form(app: &ProxyFilterApp, cx: &Context<ProxyFilterApp>) -> Option<Div> {
    let form = app.profile_form.as_ref()?;
    Some(
        v_flex()
            .gap_1()
            .child(
                h_flex()
                    .flex_wrap()
                    .items_end()
                    .gap_2()
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w(px(140.))
                            .child(app.profile_name.render(tr::name_form_label(), cx)),
                    )
                    .child(
                        Button::new("profile-form-ok")
                            .primary()
                            .text_label(tr::form_ok())
                            .on_click(cx.listener(|this, _, window, cx| {
                                ops::submit_form(this, window, cx);
                            })),
                    )
                    .child(
                        Button::new("profile-form-cancel")
                            .text_label(tr::form_cancel())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.profile_form = None;
                                cx.notify();
                            })),
                    ),
            )
            .when_some(form.error.clone(), |view, error| {
                view.child(crate::ui::components::hint(error, cx).text_color(cx.theme().danger))
            }),
    )
}

impl ProxyFilterApp {
    pub(super) fn copy_text(
        &mut self,
        result: anyhow::Result<String>,
        success: &'static str,
        cx: &mut App,
    ) {
        match result {
            Ok(text) => {
                cx.write_to_clipboard(ClipboardItem::new_string(text));
                self.message(success);
            }
            Err(err) => self.problem(&err),
        }
    }
}
