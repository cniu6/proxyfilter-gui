//! Process messages and CLI help. Option spellings are stable in both languages.

crate::i18n::catalog! {
    namespace = "cli";
    help;
    duplicate_dir;
    missing_dir;
    duplicate_duration;
    invalid_duration;
    headless_required;
    service_no_duration;
    unknown_option;
    #[cfg(feature = "desktop")]
    startup_title;
    #[cfg(feature = "desktop")]
    startup_advice;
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
}
