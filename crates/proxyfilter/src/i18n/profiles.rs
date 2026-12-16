//! Localized saved-profile library, import review and inline forms.
//! Keep raw configurations, user names and paths out of previews; render only
//! counts, neutral action labels and catalog text in either language.
#[cfg(test)]
use proxyfilter_core::{AppConfig, EngineMode, ExportFormat};

pub(crate) mod diff;
pub(crate) mod form;
mod library;
pub(crate) mod ops;

crate::i18n::catalog! {
    namespace = "profiles";
    current_profile;
    formats;
    selected(format);
    preview;
    import_profile;
    preview_hint;
    routing_hint;
    replace_hint;
    replace_routes;
    allow_pac;
    replace_profile;
    cancel_import;
    canceled;
    export_profile;
    export_hint;
    export_file(extension);
    saved(folder, file);
    copy_profile;
    copied;
    unsaved;
    empty_clipboard;
    ready;
    imported;
    details(version, engine, nodes, rules, enabled, bindings);
    routing(address, action);
    pac_allowed;
    pac_unconfirmed;
    fixed_proxy;
    fixed_nic;
    adaptive_direct;
    adaptive_strict;
    library_title;
    library_hint;
    unarchived;
    save_as;
    new_blank;
    refresh;
    retry;
    read_error(reason);
    reading;
    empty_library;
    current_badge;
    modified(time);
    switch;
    copy;
    rename;
    export;
    collapse_export;
    export_tip;
    store_file;
    collapse;
    delete_active_tip;
    corrupt_fallback;
    active_label(name);
    unarchived_name;
    row_summary(nodes, rules, enabled, action);
    fallback_title;
    name_form_label;
    import_name_label;
    form_ok;
    form_cancel;
    name_empty;
    name_too_long;
    name_limit;
    name_duplicate;
    saved_blank(name);
    saved_current(name);
    renamed(name);
    copied_as(name);
    deleted;
    draft_blocks_save;
    exported_file(path);
    import_as;
    import_as_tip;
    imported_as(name);
    native_hint;
    external_hint;
    import_as_hint;
    diff_nodes(before, after);
    diff_rules(before, after, enabled_before, enabled_after);
    diff_action(before, after);
    diff_rich_fields;
    diff_unchanged;
    switch_blocked;
    switched;
    switched_with_backup(name);
    modal_title;
    modal_subtitle;
    live_config;
    live_hint;
    schema_badge;
    open_file;
    save_file;
    paste_clipboard;
    format_toml;
    reload_toml;
    save_to_profile;
    apply_live;
    save_as_new;
    valid_check(nodes, groups, rules);
    parse_error_at(line, col);
    imported_file(path);
    file_too_large;
    saved_profile_file(name);
    applied_live_toml;
    confirm_delete;
    unsaved_changes;
    ext_convert_hint;
    close_modal;
    rename_inline;
    default_config;
    drag_reorder_hint;
    discard_title;
    discard_warning;
    delete_title;
    confirm_delete_named(name);
}

/// Keep each format paired with the same button index in both locales.
#[cfg(test)]
pub(crate) fn choices() -> [(ExportFormat, &'static str); 4] {
    use ExportFormat::*;
    [
        (Toml, "TOML"),
        (Json, "JSON"),
        (ProxifierPpx, "Proxifier PPX"),
        (ClashYaml, "Clash YAML"),
    ]
}

/// An external routing import never changes local PAC consent.
#[cfg(test)]
pub(crate) fn confirmation(external: bool, cfg: &AppConfig) -> &'static str {
    if external {
        replace_routes()
    } else if cfg.active_engine == EngineMode::SystemProxyPac && cfg.manual_pac_enabled {
        allow_pac()
    } else {
        replace_profile()
    }
}

/// Rebuild text at render time so a reviewed profile is not localized in storage.
#[cfg(test)]
pub(crate) fn summary(cfg: &AppConfig, engine: &str) -> Vec<String> {
    let action = library::action_text(&cfg.default_action);
    let mut lines = vec![
        details(
            cfg.schema_version,
            engine,
            cfg.proxies.len(),
            cfg.rules.len(),
            cfg.rules.iter().filter(|r| r.enabled).count(),
            cfg.nic_bindings.len(),
        ),
        routing(&cfg.mixed_listen_addr, action),
    ];
    if cfg.active_engine == EngineMode::SystemProxyPac {
        lines.push(
            if cfg.manual_pac_enabled {
                pac_allowed()
            } else {
                pac_unconfirmed()
            }
            .into(),
        );
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::{choices, confirmation, summary};
    use crate::i18n::{with_locale, Locale};
    #[cfg(test)]
    use proxyfilter_core::ExportFormat;
    use proxyfilter_core::{AppConfig, EngineMode, RuleAction};

    #[test]
    fn same_review_can_switch_language_without_exposing_identifiers() {
        let profile = AppConfig {
            mixed_listen_addr: "[::1]:8181".into(),
            default_action: RuleAction::Proxy("private-node-name".into()),
            ..Default::default()
        };
        for (locale, title, action) in [
            (Locale::En, "Profile v", "Selected proxy"),
            (Locale::Zh, "配置 v", "指定代理"),
        ] {
            with_locale(locale, || {
                let text = summary(&profile, "Mixed").join("\n");
                assert!(
                    text.contains(title) && text.contains(action) && text.contains("[::1]:8181")
                );
                assert!(!text.contains("private-node-name"));
                assert_eq!(
                    choices().map(|(format, _)| format),
                    [
                        ExportFormat::Toml,
                        ExportFormat::Json,
                        ExportFormat::ProxifierPpx,
                        ExportFormat::ClashYaml
                    ]
                );
            });
        }
    }

    #[test]
    fn both_languages_distinguish_adaptive_fallback_without_printing_candidate_ids() {
        for (locale, allowed, strict) in [
            (Locale::En, "direct fallback allowed", "no direct fallback"),
            (Locale::Zh, "允许回退直连", "不回退直连"),
        ] {
            with_locale(locale, || {
                for (fallback_direct, expected) in [(true, allowed), (false, strict)] {
                    let profile = AppConfig {
                        default_action: RuleAction::AdaptiveGroup {
                            candidates: vec!["private-candidate".into()],
                            fallback_direct,
                            max_latency_ms: 80,
                        },
                        ..Default::default()
                    };
                    let text = summary(&profile, "Mixed").join("\n");
                    assert!(text.contains(expected));
                    assert!(!text.contains("private-candidate"));
                }
            });
        }
    }

    #[test]
    fn distinguish_pac_opt_in_from_external_routes_and_unconfirmed_profiles() {
        for (locale, consent, routes, unconfirmed) in [
            (
                Locale::En,
                "allow local PAC",
                "Replace routes",
                "requires confirmation",
            ),
            (Locale::Zh, "允许本机 PAC", "确认替换路由", "尚未确认"),
        ] {
            with_locale(locale, || {
                let mut cfg = AppConfig {
                    active_engine: EngineMode::SystemProxyPac,
                    manual_pac_enabled: true,
                    ..Default::default()
                };
                assert!(confirmation(false, &cfg).contains(consent));
                assert_eq!(confirmation(true, &cfg), routes);
                cfg.manual_pac_enabled = false;
                assert!(!confirmation(false, &cfg).contains(consent));
                assert!(summary(&cfg, "PAC").last().unwrap().contains(unconfirmed));
            });
        }
    }
}
