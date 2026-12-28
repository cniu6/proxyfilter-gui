//! Process messages and CLI help. Option spellings are stable in both languages.

/// The guide ships beside the CLI; its file name is data, not translatable copy.
const AGENT_GUIDE: &str = "agent-readme.md";

/// Zero-argument help used by `--help` and `-h`. The guide pointer is rendered
/// from a catalog argument so the Latin file name stays out of translations.
pub(crate) fn help() -> String {
    help_text(AGENT_GUIDE, crate::VERSION)
}

#[cfg(feature = "console")]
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
    #[cfg_attr(target_os = "linux", allow(dead_code))]
    run_linux_only;
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    run_not_running;
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    run_no_library;
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    run_static;
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    run_other_arch;
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    run_privileged;
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    run_go;
    #[cfg_attr(windows, allow(dead_code))]
    service_failed;
    #[cfg(feature = "console")]
    startup_title;
    #[cfg(feature = "console")]
    startup_advice;
    #[cfg(feature = "console")]
    startup_advice_running;
    #[cfg(feature = "console")]
    startup_advice_access;
    #[cfg(feature = "console")]
    startup_error_label;
    #[cfg(feature = "console")]
    startup_detail_label;
    #[cfg(feature = "console")]
    startup_code_label;
    #[cfg(feature = "console")]
    startup_advice_label;
    #[cfg(feature = "console")]
    startup_safety_note;
    #[cfg(feature = "console")]
    startup_open_dir;
    #[cfg(feature = "console")]
    startup_open_dir_failed;
    #[cfg(feature = "console")]
    startup_copy_diag;
    #[cfg(feature = "console")]
    startup_copied;
    #[cfg(feature = "console")]
    startup_close;
    #[cfg(feature = "console")]
    window_error;
    #[cfg(feature = "console")]
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    no_display;
    #[cfg(feature = "console")]
    graphics_error_title;
    #[cfg(feature = "console")]
    graphics_error_body_text(api, os);
}
