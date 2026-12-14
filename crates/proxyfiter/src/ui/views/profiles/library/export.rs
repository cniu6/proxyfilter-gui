//! Expanded per-row export picker: format chips plus copy-to-clipboard or
//! write the serialized profile under `data_dir/exports/`.
use crate::i18n::profiles as tr;
use crate::ui::views::profiles::model::ProfileRow;
use crate::ui::views::profiles::FORMATS;
use crate::ui::{components::hint, fields::choice, ProxyFiterApp};
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex, v_flex, Sizable,
};
use gpui_kit::*;
use proxyfiter_core::ExportFormat;

pub(super) fn export_row(
    app: &ProxyFiterApp,
    row: &ProfileRow,
    cx: &Context<ProxyFiterApp>,
) -> Div {
    let id = row.id.clone();
    let fmt = app
        .profile_export
        .as_ref()
        .map(|export| export.format)
        .unwrap_or(ExportFormat::Toml);
    let frame = app.frame();
    // This row only renders while `profile_export.id == row.id`, so the
    // format chips may update the picker state unconditionally.
    v_flex()
        .gap_1()
        .child(
            h_flex()
                .items_center()
                .gap_1()
                .flex_wrap()
                .children(FORMATS.iter().enumerate().map(|(i, (f, label))| {
                    choice(("profile-export-fmt", i), *label, fmt == *f, cx).on_click(cx.listener(
                        move |this, _, _, cx| {
                            if let Some(open) = &mut this.profile_export {
                                open.format = *f;
                            }
                            cx.notify();
                        },
                    ))
                }))
                .child({
                    let id = id.clone();
                    Button::new(format!("profile-{id}-export-copy"))
                        .small()
                        .outline()
                        .label(tr::copy())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if !this.allows(frame) {
                                return;
                            }
                            let result = this.core.export_profile(&id, fmt);
                            this.copy_text(result, tr::copied(), cx);
                            cx.notify();
                        }))
                })
                .child({
                    let id = id.clone();
                    Button::new(format!("profile-{id}-export-file"))
                        .small()
                        .outline()
                        .label(tr::store_file())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if !this.allows(frame) {
                                return;
                            }
                            export_profile_file(this, &id, fmt);
                            cx.notify();
                        }))
                })
                .child(
                    Button::new(format!("profile-{id}-export-close"))
                        .small()
                        .ghost()
                        .label(tr::collapse())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.profile_export = None;
                            cx.notify();
                        })),
                ),
        )
        .child(hint(tr::export_tip(), cx))
}

/// Write one profile's serialized text under `data_dir/exports/`. Small
/// synchronous IO on the UI thread, same as the current-config export.
fn export_profile_file(app: &mut ProxyFiterApp, id: &str, format: ExportFormat) {
    match app.core.export_profile(id, format) {
        Ok(text) => {
            let dir = app.core.data_dir.join("exports");
            let name = format!(
                "profile-{id}-{}",
                chrono::Local::now().format("%Y%m%d-%H%M%S")
            );
            let path = dir.join(format!("{name}.{}", format.extension()));
            match std::fs::create_dir_all(&dir).and_then(|()| std::fs::write(&path, text)) {
                Ok(()) => app.message(tr::exported_file(path.display().to_string())),
                Err(err) => app.problem(&anyhow::Error::from(err)),
            }
        }
        Err(err) => app.problem(&err),
    }
}
