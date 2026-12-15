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
    window_error;
}
