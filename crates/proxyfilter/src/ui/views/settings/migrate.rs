//! Moving the whole setup to another computer: one file out, one file in.
//! Importing shows what the file would change and asks first.

use crate::i18n::batch_io as tr;
use crate::ui::components::setting_icon_row;
use crate::ui::views::batch_io::files;
use crate::ui::views::profiles::file_dialog;
use crate::ui::widgets::control::ControlExt;
use crate::ui::{fakeip_inputs, prefs::UiPrefs, Confirm, ProxyFilterApp};
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::{button::Button, h_flex, Disableable};
use gpui_kit::*;
use proxyfilter_core::{decode_bundle, summarize_bundle, ConfigBundle, MAX_BUNDLE_BYTES};

pub(super) fn row(app: &ProxyFilterApp, cx: &mut Context<ProxyFilterApp>) -> Div {
    let buttons = h_flex()
        .gap_2()
        .flex_wrap()
        .child(
            Button::new("export-all")
                .icon(AssetIcon::Upload)
                .text_label(tr::all_export())
                .disabled(app.bundle_pending)
                .on_click(cx.listener(|this, _, window, cx| {
                    // The file holds proxy passwords in clear.
                    if this.core.is_encrypted() {
                        this.confirm = Some(Confirm::ExportBundle);
                        cx.notify();
                    } else {
                        export(this, window, cx);
                    }
                })),
        )
        .child(
            Button::new("import-all")
                .icon(AssetIcon::Download)
                .text_label(tr::all_import())
                .disabled(app.bundle_pending)
                .on_click(cx.listener(|_, _, window, cx| pick(window, cx))),
        );
    setting_icon_row(
        AssetIcon::FolderOpen,
        tr::all_title(),
        tr::all_summary(),
        buttons,
        cx,
    )
}

pub(in crate::ui) fn export(
    app: &mut ProxyFilterApp,
    window: &mut Window,
    cx: &mut Context<ProxyFilterApp>,
) {
    if app.bundle_pending {
        return;
    }
    app.bundle_pending = true;
    let ui_prefs = app.current_prefs().encode();
    let core = std::sync::Arc::clone(&app.core);
    let task = cx
        .background_executor()
        .spawn(async move { core.export_bundle(ui_prefs) });
    let handle = window.window_handle();
    cx.spawn(async move |weak, cx| {
        let result = task.await;
        let _ = handle.update(cx, |_, window, cx| {
            let _ = weak.update(cx, |app, cx| {
                app.bundle_pending = false;
                match result {
                    Ok(text) => files::save(app, text, "proxyfilter-all.toml", window, cx),
                    Err(err) => app.problem(&err),
                }
                cx.notify();
            });
        });
    })
    .detach();
    cx.notify();
}

/// Read and check a chosen file, then show what it would change.
fn pick(window: &mut Window, cx: &mut Context<ProxyFilterApp>) {
    let chosen = file_dialog::prompt_open_file(
        crate::i18n::profiles::open_file(),
        file_dialog::owner_of(window),
        cx,
    );
    cx.spawn(async move |weak, cx| {
        let result: anyhow::Result<Option<ConfigBundle>> = match chosen.await.into_path() {
            Ok(Some(path)) => {
                cx.background_executor()
                    .spawn(async move {
                        decode_bundle(&files::read_capped(&path, MAX_BUNDLE_BYTES)?).map(Some)
                    })
                    .await
            }
            Ok(None) => Ok(None),
            Err(err) => Err(err),
        };
        let _ = weak.update(cx, |app, cx| {
            match result {
                Ok(Some(bundle)) => {
                    app.pending_bundle = Some(Box::new(bundle));
                    app.confirm = Some(Confirm::ImportBundle);
                }
                Ok(None) => {}
                Err(err) => app.problem(&err),
            }
            cx.notify();
        });
    })
    .detach();
}

/// The text of the confirmation: counts and what starts listening, never
/// addresses of nodes or credentials.
pub(in crate::ui) fn review(app: &ProxyFilterApp) -> String {
    let Some(bundle) = app.pending_bundle.as_deref() else {
        return String::new();
    };
    let summary = summarize_bundle(bundle);
    let mut lines = vec![
        tr::all_confirm_body(
            summary.nodes,
            summary.groups,
            summary.chains,
            summary.rules,
            summary.profiles,
        ),
        tr::all_confirm_listen(summary.listen, summary.ports),
    ];
    if summary.auto_start {
        lines.push(tr::all_confirm_autostart().to_owned());
    }
    if summary.adapter_bound > 0 {
        lines.push(tr::all_confirm_adapters(summary.adapter_bound));
    }
    lines.join("\n")
}

pub(in crate::ui) fn apply(
    app: &mut ProxyFilterApp,
    window: &mut Window,
    cx: &mut Context<ProxyFilterApp>,
) {
    let Some(bundle) = app.pending_bundle.take() else {
        return;
    };
    let has_draft =
        app.rule.is_some() || app.node.is_some() || app.group.is_some() || app.chain.is_some();
    if has_draft {
        app.error(crate::i18n::profiles::ops::switch_blocker_text());
        return;
    }
    let frame = app.frame();
    if app.bundle_pending || !app.allows(frame) {
        return;
    }
    app.bundle_pending = true;
    app.gate.invalidate();
    let preferences = bundle.preferences;
    let ui_prefs = UiPrefs::parse(&bundle.ui_prefs);
    let has_ui_prefs = !bundle.ui_prefs.trim().is_empty();
    let core = std::sync::Arc::clone(&app.core);
    let task = cx.background_executor().spawn(async move {
        core.import_bundle(*bundle)?;
        core.save_preferences(preferences)
    });
    let handle = window.window_handle();
    cx.spawn(async move |weak, cx| {
        let result = task.await;
        let _ = handle.update(cx, |_, window, cx| {
            let _ = weak.update(cx, |app, cx| {
                app.bundle_pending = false;
                app.gate.invalidate();
                match result {
                    Ok(()) => {
                        if has_ui_prefs {
                            adopt(app, ui_prefs, window, cx);
                        }
                        reload_forms(app, window, cx);
                        app.activate_language(preferences.language, window, cx);
                        app.success(tr::all_imported());
                    }
                    Err(err) => app.problem(&err),
                }
                cx.notify();
            });
        });
    })
    .detach();
    cx.notify();
}

/// Take over the other computer's look and layout. Where its window sat and
/// how its desktop frames windows stay with that computer.
fn adopt(
    app: &mut ProxyFilterApp,
    saved: UiPrefs,
    window: &mut Window,
    cx: &mut Context<ProxyFilterApp>,
) {
    app.set_theme(saved.theme, window, cx);
    app.set_backdrop(saved.backdrop, window, cx);
    app.set_animations(saved.animations);
    app.set_close_to_tray(saved.close_to_tray);
    app.set_ui_scale(saved.ui_scale, window, cx);
    app.trim_memory = saved.trim_memory;
    app.desk.nav = saved.nav;
    app.desk.band = saved.band;
    app.desk.refresh_secs = saved.refresh_secs;
    app.desk.details = saved.details;
    app.desk.details_width = saved.details_width;
    app.desk.hold_order = saved.hold_order;
    app.desk.tables = saved.tables;
    app.desk.dialogs = saved.dialogs;
    app.conn_view.grouped = saved.conn_grouped;
    app.save_ui_prefs();
}

fn reload_forms(app: &mut ProxyFilterApp, window: &mut Window, cx: &mut Context<ProxyFilterApp>) {
    let cfg = app.core.config.read().clone();
    app.listener
        .set_text(cfg.mixed_listen_addr.clone(), window, cx);
    app.exempt_procs_input
        .set_text(cfg.dns_and_leak.exempt_process_names.join(", "), window, cx);
    app.fakeip_inputs = fakeip_inputs::FakeIpInputs::new(&cfg.dns_and_leak.server, window, cx);
    app.rule_group_filter = None;
    app.rule_screen.reset_after_profile_switch();
    app.node_batch.clear();
    app.rule_batch.clear();
    app.tester.result = None;
    crate::ui::views::profiles::ops::refresh(app, cx);
}
