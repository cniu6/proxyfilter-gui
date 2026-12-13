//! Saved routing snapshots ("profiles") managed next to the live settings.
//! Clipboard import has a review step: the reviewed object, not a second
//! read, is passed to the runtime only after the user confirms replacement.
mod current;
mod export;
mod import;
mod library;
mod model;
pub(in crate::ui) mod ops;

pub(in crate::ui) use model::{FormKind, ProfileExport, ProfileForm};

use super::pac;
use crate::ui::{components::hint, ProxyFiterApp};
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex,
    theme::ActiveTheme,
    v_flex, Sizable,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfiter_core::{AppConfig, ExportFormat};

/// Export formats offered by both the current-config card and row export.
const FORMATS: [(ExportFormat, &str); 4] = [
    (ExportFormat::Toml, "TOML"),
    (ExportFormat::Json, "JSON"),
    (ExportFormat::ProxifierPpx, "Proxifier PPX"),
    (ExportFormat::ClashYaml, "Clash YAML"),
];

/// Render only sanitized metadata; do not keep serialized exports in the app state.
pub(crate) fn render(app: &ProxyFiterApp, cx: &mut Context<ProxyFiterApp>) -> Div {
    v_flex()
        .gap_3()
        .child(library::render(app, cx))
        .child(current::render(app, cx))
        .child(import::render(app, cx))
        .child(export::render(app, cx))
        .child(pac::render(app, cx))
}

/// The single inline name form shared by the library strip, row forms and
/// the quick-bar save-as. Callers decide *when* it may appear; at most one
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
                            .child(app.profile_name.render("档案名称", cx)),
                    )
                    .child(
                        Button::new("profile-form-ok")
                            .small()
                            .primary()
                            .label("确定")
                            .on_click(cx.listener(|this, _, _, cx| {
                                ops::submit_form(this, cx);
                            })),
                    )
                    .child(
                        Button::new("profile-form-cancel")
                            .small()
                            .outline()
                            .label("取消")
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
    vec![
        cfg.profile_summary(),
        format!(
            "监听：{} · 默认动作：{}",
            cfg.mixed_listen_addr,
            model::action_label(&cfg.default_action)
        ),
    ]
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
            Err(err) => self.error(err),
        }
    }
}
