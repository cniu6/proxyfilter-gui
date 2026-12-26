//! Batch text to and from files the user picks.

use super::validate_text;
use crate::i18n::profiles as tr;
use crate::problem::Problem;
use crate::ui::views::profiles::file_dialog;
use crate::ui::ProxyFilterApp;
use gpui_kit::*;
use proxyfilter_core::MAX_BUNDLE_BYTES;
use std::io::Read;
use std::path::Path;

/// Write `text` where the user says; nothing happens if they cancel.
pub(in crate::ui) fn save(
    app: &ProxyFilterApp,
    text: String,
    name: &str,
    window: &mut Window,
    cx: &mut Context<ProxyFilterApp>,
) {
    let pick = file_dialog::prompt_save_toml_file(
        app.core.data_dir.clone(),
        name.to_owned(),
        file_dialog::owner_of(window),
        cx,
    );
    cx.spawn(async move |weak, cx| {
        let result = match pick.await.into_path() {
            Ok(Some(path)) => {
                cx.background_executor()
                    .spawn(async move {
                        crate::core::write_private(&path, text.as_bytes())?;
                        Ok::<_, anyhow::Error>(Some(path.display().to_string()))
                    })
                    .await
            }
            Ok(None) => Ok(None),
            Err(err) => Err(err),
        };
        let _ = weak.update(cx, |app, cx| {
            match result {
                Ok(Some(path)) => app.success(tr::exported_file(path)),
                Ok(None) => {}
                Err(err) => app.problem(&err),
            }
            cx.notify();
        });
    })
    .detach();
}

/// Read a picked text file of at most `limit` bytes.
pub(in crate::ui) fn read_capped(path: &Path, limit: usize) -> anyhow::Result<String> {
    let mut raw = String::new();
    crate::core::open_file(path)?
        .take(limit as u64 + 1)
        .read_to_string(&mut raw)?;
    if raw.len() > limit {
        anyhow::bail!(Problem::new(tr::file_too_large, "PF5306"));
    }
    Ok(raw)
}

/// Fill the open import box from a file; the user still confirms the import.
pub(super) fn open_into_editor(
    app: &mut ProxyFilterApp,
    window: &mut Window,
    cx: &mut Context<ProxyFilterApp>,
) {
    let Some(editor) = app.batch_io.as_ref().map(|m| m.editor.entity_id()) else {
        return;
    };
    let pick = file_dialog::prompt_open_file(tr::open_file(), file_dialog::owner_of(window), cx);
    let handle = window.window_handle();
    cx.spawn(async move |weak, cx| {
        let result = match pick.await.into_path() {
            Ok(Some(path)) => {
                cx.background_executor()
                    .spawn(async move { read_capped(&path, MAX_BUNDLE_BYTES).map(Some) })
                    .await
            }
            Ok(None) => Ok(None),
            Err(err) => Err(err),
        };
        let _ = handle.update(cx, |_, window, cx| {
            let _ = weak.update(cx, |app, cx| {
                match result {
                    Ok(Some(text)) => {
                        if let Some(m) = app
                            .batch_io
                            .as_mut()
                            .filter(|m| m.editor.entity_id() == editor)
                        {
                            m.status = validate_text(m.kind, &text);
                            m.editor
                                .update(cx, |ed, cx| ed.replace_all(text, window, cx));
                        }
                    }
                    Ok(None) => {}
                    Err(err) => app.problem(&err),
                }
                cx.notify();
            });
        });
    })
    .detach();
}
