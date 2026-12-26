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
use proxyfilter_core::{
    decode_bundle, summarize_bundle, BundleSummary, ConfigBundle, MAX_BUNDLE_BYTES,
};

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
        let mut exported = None;
        // Always release `bundle_pending` on the entity even if the window
        // closed or hid to the tray while exporting.
        let _ = weak.update(cx, |app, cx| {
            app.bundle_pending = false;
            match result {
                Ok(text) => exported = Some(text),
                Err(err) => app.problem(&err),
            }
            cx.notify();
        });
        if let Some(text) = exported {
            let _ = handle.update(cx, |_, window, cx| {
                let _ = weak.update(cx, |app, cx| {
                    files::save(app, text, "proxyfilter-all.toml", window, cx);
                    cx.notify();
                });
            });
        }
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

/// The text of the confirmation: counts and security-critical settings, never
/// addresses of nodes or credentials.
pub(in crate::ui) fn review(app: &ProxyFilterApp) -> String {
    let Some(bundle) = app.pending_bundle.as_deref() else {
        return String::new();
    };
    format_review(&summarize_bundle(bundle))
}

fn format_review(summary: &BundleSummary) -> String {
    let mut lines = vec![
        tr::all_confirm_body(
            summary.nodes,
            summary.groups,
            summary.chains,
            summary.rules,
            summary.profiles,
        ),
        tr::all_confirm_engine(summary.active_engine.short_name()),
    ];
    if summary.tun_ipv6 {
        lines.push(tr::all_confirm_tun_ipv6().to_owned());
    }
    lines.push(tr::all_confirm_listen(&summary.listen, summary.ports));
    let non_loopback = summary.non_loopback_ports + usize::from(summary.non_loopback_listen);
    if non_loopback > 0 {
        lines.push(tr::all_confirm_nonloopback(non_loopback));
    }
    let auth_state = if summary.mixed_auth {
        tr::all_confirm_on()
    } else {
        tr::all_confirm_off()
    };
    if summary.ports > 0 {
        lines.push(tr::all_confirm_auth_with_ports(
            auth_state,
            summary.auth_ports,
            summary.ports,
        ));
    } else {
        lines.push(tr::all_confirm_auth(auth_state));
    }
    let mut dns_parts = Vec::new();
    if summary.dns_enabled {
        dns_parts.push(tr::all_confirm_dns_server());
    }
    if summary.dns_app_lookups {
        dns_parts.push(tr::all_confirm_dns_app_lookups());
    }
    if summary.dns_doh_only {
        dns_parts.push(tr::all_confirm_dns_doh_only());
    } else if summary.dns_doh {
        dns_parts.push(tr::all_confirm_dns_doh());
    }
    if summary.dns_custom_upstreams {
        dns_parts.push(tr::all_confirm_dns_custom_upstreams());
    }
    if !dns_parts.is_empty() {
        lines.push(tr::all_confirm_dns(dns_parts.join(" / ")));
    }
    if summary.tls_skip_verify_nodes > 0 {
        lines.push(tr::all_confirm_tls_skip_verify(
            summary.tls_skip_verify_nodes,
        ));
    }
    if summary.loop_detection_disabled {
        lines.push(tr::all_confirm_loop_detection_off().to_owned());
    }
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
    if app.pending_bundle.is_none() {
        return;
    }
    // Check all blockers before taking `pending_bundle` so blocked attempts
    // never discard the parsed bundle.
    let has_draft = app.rule.is_some()
        || app.node.is_some()
        || app.group.is_some()
        || app.chain.is_some()
        || app.ports.draft.is_some();
    if has_draft {
        app.error(crate::i18n::profiles::ops::switch_blocker_text());
        return;
    }
    let frame = app.frame();
    if app.bundle_pending || !app.allows(frame) {
        return;
    }
    let Some(bundle) = app.pending_bundle.take() else {
        return;
    };
    app.bundle_pending = true;
    app.gate.invalidate();
    let preferences = bundle.preferences;
    let ui_prefs = UiPrefs::parse(&bundle.ui_prefs);
    let has_ui_prefs = !bundle.ui_prefs.trim().is_empty();
    let core = std::sync::Arc::clone(&app.core);
    let task = cx.background_executor().spawn(async move {
        let imported = core.import_bundle(*bundle);
        let prefs_err = if imported.is_ok() {
            core.save_preferences(preferences).err()
        } else {
            None
        };
        (imported, prefs_err)
    });
    let handle = window.window_handle();
    cx.spawn(async move |weak, cx| {
        let (imported, mut prefs_err) = task.await;
        // Always release `bundle_pending` and invalidate `gate` on the entity
        // even if the window closed while importing.
        let mut import_ok = false;
        let _ = weak.update(cx, |app, cx| {
            app.bundle_pending = false;
            app.gate.invalidate();
            match imported {
                Ok(()) => import_ok = true,
                Err(err) => {
                    app.problem(&err);
                    cx.notify();
                }
            }
        });
        if !import_ok {
            return;
        }
        let mut ui_prefs = has_ui_prefs.then_some(ui_prefs);
        // When `import_bundle` succeeded, always reload forms and adopt UI
        // preferences even if `save_preferences` later failed.
        let applied_in_window = handle
            .update(cx, |_, window, cx| {
                weak.update(cx, |app, cx| {
                    if let Some(saved) = ui_prefs.take() {
                        adopt(app, saved, window, cx);
                    }
                    reload_forms(app, window, cx);
                    match prefs_err.take() {
                        None => {
                            app.activate_language(preferences.language, window, cx);
                            app.success(tr::all_imported());
                        }
                        Some(err) => app.problem(&err),
                    }
                    cx.notify();
                })
                .is_ok()
            })
            .unwrap_or(false);
        if !applied_in_window {
            let _ = weak.update(cx, |app, cx| {
                if let Some(saved) = ui_prefs.take() {
                    adopt_detached(app, saved);
                }
                reset_entity_after_import(app, cx);
                app.pending_form_reload = true;
                match prefs_err.take() {
                    None => {
                        app.custom_locale = None;
                        app.save_ui_prefs();
                        crate::i18n::activate(preferences.language);
                        app.success(tr::all_imported());
                    }
                    Some(err) => app.problem(&err),
                }
                cx.refresh_windows();
                cx.notify();
            });
        }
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

/// Persist imported UI preferences when no window is mounted; the next window
/// opened from the tray reads them from `app.current_prefs()`.
fn adopt_detached(app: &mut ProxyFilterApp, saved: UiPrefs) {
    app.theme = saved.theme;
    app.backdrop = saved.backdrop;
    app.set_animations(saved.animations);
    app.set_close_to_tray(saved.close_to_tray);
    app.ui_scale = saved.ui_scale;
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

fn reset_entity_after_import(app: &mut ProxyFilterApp, cx: &mut Context<ProxyFilterApp>) {
    app.rule_group_filter = None;
    app.rule_screen.reset_after_profile_switch();
    app.node_batch.clear();
    app.rule_batch.clear();
    app.tester.result = None;
    crate::ui::views::profiles::ops::refresh(app, cx);
}

pub(in crate::ui) fn reload_forms(
    app: &mut ProxyFilterApp,
    window: &mut Window,
    cx: &mut Context<ProxyFilterApp>,
) {
    app.pending_form_reload = false;
    let cfg = app.core.config.read().clone();
    app.listener
        .set_text(cfg.mixed_listen_addr.clone(), window, cx);
    app.exempt_procs_input
        .set_text(cfg.dns_and_leak.exempt_process_names.join(", "), window, cx);
    app.fakeip_inputs = fakeip_inputs::FakeIpInputs::new(&cfg.dns_and_leak.server, window, cx);
    reset_entity_after_import(app, cx);
}

#[cfg(test)]
mod tests {
    use super::format_review;
    use crate::i18n::{with_locale, Locale};
    use proxyfilter_core::{BundleSummary, EngineMode};

    fn full_summary() -> BundleSummary {
        BundleSummary {
            nodes: 3,
            groups: 1,
            chains: 1,
            rules: 5,
            profiles: 2,
            ports: 2,
            listen: "127.0.0.1:8765".into(),
            auto_start: true,
            adapter_bound: 1,
            active_engine: EngineMode::MixedInbound,
            tun_ipv6: true,
            non_loopback_listen: false,
            non_loopback_ports: 1,
            mixed_auth: true,
            auth_ports: 1,
            dns_enabled: true,
            dns_app_lookups: true,
            dns_doh: true,
            dns_doh_only: true,
            dns_custom_upstreams: true,
            tls_skip_verify_nodes: 2,
            loop_detection_disabled: true,
        }
    }

    #[test]
    fn review_surfaces_security_critical_settings_in_en_and_zh() {
        let summary = full_summary();
        with_locale(Locale::En, || {
            let text = format_review(&summary);
            assert!(text.contains("Mixed"));
            assert!(text.contains("IPv6"));
            assert!(text.contains("beyond loopback"));
            assert!(text.contains("1/2"));
            assert!(text.contains("DoH only"));
            assert!(text.contains("custom DNS upstreams"));
            assert!(text.contains("TLS"));
            assert!(text.contains("loop detection"));
        });
        with_locale(Locale::Zh, || {
            let text = format_review(&summary);
            assert!(text.contains("Mixed"));
            assert!(text.contains("IPv6"));
            assert!(text.contains("非回环"));
            assert!(text.contains("1/2"));
            assert!(text.contains("仅使用 DoH"));
            assert!(text.contains("自定义上游 DNS"));
            assert!(text.contains("TLS"));
            assert!(text.contains("循环检测"));
        });
    }
}
