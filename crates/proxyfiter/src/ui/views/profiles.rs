//! Saved routing snapshots ("profiles") managed next to the live settings.
//! Clipboard import has a review step: the reviewed object, not a second read,
//! is passed to the runtime only after the user confirms replacement.
mod current;
mod export;
mod import;
mod library;
mod model;
pub(in crate::ui) mod ops;

pub(in crate::ui) use model::{FormKind, ProfileExport, ProfileForm};

use super::pac;
use crate::i18n::profiles as tr;
use crate::ui::{components::hint, mode_label, ProxyFiterApp};
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex,
    theme::ActiveTheme,
    v_flex, Sizable,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfiter_core::AppConfig;

/// Export formats offered by both the current-config card and row export.
pub(in crate::ui) const FORMATS: [(proxyfiter_core::ExportFormat, &str); 4] = [
    (proxyfiter_core::ExportFormat::Toml, "TOML"),
    (proxyfiter_core::ExportFormat::Json, "JSON"),
    (proxyfiter_core::ExportFormat::ProxifierPpx, "Proxifier PPX"),
    (proxyfiter_core::ExportFormat::ClashYaml, "Clash YAML"),
];

/// Render only sanitized metadata; serialized exports never live in app state.
pub(crate) fn render(app: &ProxyFiterApp, cx: &mut Context<ProxyFiterApp>) -> Div {
    v_flex()
        .gap_3()
        .child(library::render(app, cx))
        .child(current::render(app, cx))
        .child(import::render(app, cx))
        .child(export::render(app, cx))
        .child(pac::render(app, cx))
}

/// The single inline name form shared by the library strip, row forms and the
/// quick-bar save-as. Callers decide *when* it may appear; at most one
/// `profile_form` exists, so the button ids never collide.
pub(in crate::ui) fn name_form(app: &ProxyFiterApp, cx: &Context<ProxyFiterApp>) -> Option<Div> {
    let form = app.profile_form.as_ref()?;
    Some(
        v_flex()
            .gap_1()
            .child(
                h_flex()
                    .items_center()
                    .gap_2()
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w(px(200.))
                            .child(app.profile_name.render(tr::name_form_label(), cx)),
                    )
                    .child(
                        Button::new("profile-form-ok")
                            .small()
                            .primary()
                            .label(tr::form_ok())
                            .on_click(cx.listener(|this, _, window, cx| {
                                ops::submit_form(this, window, cx);
                            })),
                    )
                    .child(
                        Button::new("profile-form-cancel")
                            .small()
                            .outline()
                            .label(tr::form_cancel())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.profile_form = None;
                                cx.notify();
                            })),
                    ),
            )
            .when_some(form.error.clone(), |view, error| {
                view.child(hint(error, cx).text_color(cx.theme().danger))
            }),
    )
}

/// Sanitized summary lines for a configuration snapshot (live or preview).
fn summary(cfg: &AppConfig) -> Vec<String> {
    tr::summary(cfg, mode_label(cfg.active_engine))
}

impl ProxyFiterApp {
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
