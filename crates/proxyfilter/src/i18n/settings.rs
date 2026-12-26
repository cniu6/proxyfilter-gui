//! Language and local diagnostic settings. User data and paths never enter this catalog.
crate::i18n::catalog! {
    namespace = "settings";
    language;
    language_summary;
    follow_system;
    simplified_chinese;
    english;
    active_language(name);
    diagnostics;
    diagnostics_summary;
    available;
    unavailable;
    log_location_default;
    log_location_custom;
    retention;
    retention_summary;
    days(n);
    size_limit;
    privacy;
    clear_logs;
    saved;
    cleared;
    appearance_summary;
    autostart;
    autostart_summary;
    autostart_failed;
    autostart_welcome_summary;
    autostart_needs_admin;
    autostart_before_login;
    autostart_sign_in_only;
    autostart_no_tray;
    autostart_upgrade;
    autostart_add_tray;
    autostart_encrypted;
    autostart_takeover;
    autostart_remove_hint;
    memory;
    memory_summary;
    open_folder;
    open_folder_failed;
    welcome_guide;
    welcome_guide_summary;
    show_welcome;
    welcome_title;
    welcome_body;
    welcome_listener(address);
    welcome_engine;
    welcome_start;
    backdrop;
    backdrop_summary;
    backdrop_summary_macos;
    backdrop_auto;
    backdrop_mica;
    backdrop_mica_alt;
    backdrop_acrylic;
    backdrop_blur;
    backdrop_solid;
    animations;
    animations_summary;
    #[cfg(target_os = "linux")]
    system_frame;
    #[cfg(target_os = "linux")]
    system_frame_summary;
    ui_scale;
    ui_scale_summary;
    close_to_tray;
    close_to_tray_summary;
    close_to_tray_unsupported;
    crash_log_note;
    service_not_installed;
    service_stopped;
    service_running;
    service_pending;
    service_unknown;
    service_install;
    service_enable_and_start;
    service_uninstall;
    service_start;
    service_stop;
    service_refresh;
    service_admin_required;
    service_failed;
    service_unsafe_path;
    service_unsupported;
    service_tier_windows;
    service_tier_linux;
    service_tier_macos;
    service_manual_hint;
    service_copy_command;
    service_command_copied;
    privilege_admin;
    privilege_standard;
    privilege_standard_user;
    traditional_chinese;
    japanese;
    spanish;
    german;
    korean;
    french;
    russian;
    turkish;
    portuguese_brazil;
    hebrew;
    ukrainian;
    arabic;
    language_pack_custom(tag);
    language_pack_hint;
    diagnostic_crash_present(count);
    diagnostic_crash_none;
    tab_live_logs;
    live_logs_title;
    live_logs_summary(used, max);
    live_logs_cleared_note(count);
    live_logs_ram_only;
    live_logs_search_placeholder;
    live_logs_clear;
    live_logs_empty;
    live_logs_filter_all;
    live_logs_filter_conn;
    live_logs_filter_bypass;
    live_logs_filter_engine;
    live_logs_filter_error;
    tab_about;
    about_edition;
    about_tagline;
    about_copyright;
    about_changelog;
    about_exit;
    about_docs_title;
    about_github_title;
    about_link_download;
    about_link_guide;
    about_link_issues;
    about_link_discussions;
    about_link_releases;
    about_project_support;
    about_diag_title;
    about_diag_summary;
    about_diag_copy;
    about_diag_copied;
    about_license_title;
    about_license_summary;
    about_view_license;
    about_hide_notice;
    about_license_body;
    about_third_party_title;
    about_third_party_summary;
    about_view_third_party;
    about_data_logs_title;
    about_data_logs_summary;
    about_open_url_failed;
    clear_logs_warning;
    confirm_clear_logs;
    cli_section;
    cli_title;
    cli_always_on;
    cli_summary;
    cli_command_label;
    cli_copy_command;
    cli_command_copied;
    cli_prompt_label;
    cli_copy_prompt;
    cli_prompt_copied;
    cli_safety_note;
}

/// Each language under its own name, so it can be found from any other one.
pub(crate) fn language_name(locale: super::Locale) -> &'static str {
    use super::Locale;
    match locale {
        Locale::En => english(),
        Locale::Zh => simplified_chinese(),
        Locale::ZhTw => traditional_chinese(),
        Locale::Ja => japanese(),
        Locale::Es => spanish(),
        Locale::De => german(),
        Locale::Ko => korean(),
        Locale::Fr => french(),
        Locale::Ru => russian(),
        Locale::Tr => turkish(),
        Locale::PtBr => portuguese_brazil(),
        Locale::He => hebrew(),
        Locale::Uk => ukrainian(),
        Locale::Ar => arabic(),
    }
}
