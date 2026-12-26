//! Process messages and CLI help. Option spellings are stable in both languages.

/// The guide ships beside the CLI; its file name is data, not translatable copy.
const AGENT_GUIDE: &str = "agent-readme.md";

/// Zero-argument help used by `--help` and `-h`. The guide pointer is rendered
/// from a catalog argument so the Latin file name stays out of translations.
pub(crate) fn help() -> String {
    help_text(AGENT_GUIDE, crate::VERSION)
}

#[cfg(feature = "desktop")]
pub(crate) fn graphics_error_body() -> String {
    graphics_error_body_text("DirectX 11", "Windows")
}

crate::i18n::catalog! {
    namespace = "cli";
    help_text(guide, version);
    #[allow(dead_code)]
    agent_prompt(exe, guide, env);
    duplicate_dir;
    missing_dir;
    duplicate_duration;
    invalid_duration;
    headless_required;
    service_no_duration;
    unknown_option;
    #[cfg_attr(windows, allow(dead_code))]
    service_install_failed;
    #[cfg(feature = "desktop")]
    startup_title;
    #[cfg(feature = "desktop")]
    startup_advice;
    #[cfg(feature = "desktop")]
    startup_advice_running;
    #[cfg(feature = "desktop")]
    startup_advice_access;
    #[cfg(feature = "desktop")]
    startup_error_label;
    #[cfg(feature = "desktop")]
    startup_detail_label;
    #[cfg(feature = "desktop")]
    startup_code_label;
    #[cfg(feature = "desktop")]
    startup_advice_label;
    #[cfg(feature = "desktop")]
    startup_safety_note;
    #[cfg(feature = "desktop")]
    startup_open_dir;
    #[cfg(feature = "desktop")]
    startup_open_dir_failed;
    #[cfg(feature = "desktop")]
    startup_copy_diag;
    #[cfg(feature = "desktop")]
    startup_copied;
    #[cfg(feature = "desktop")]
    startup_close;
    #[cfg(feature = "desktop")]
    window_error;
    #[cfg(feature = "desktop")]
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    no_display;
    #[cfg(feature = "desktop")]
    graphics_error_title;
    #[cfg(feature = "desktop")]
    graphics_error_body_text(api, os);
}
