//! Localized messages for encryption at rest, unlock prompts, and PF1040-PF1048 errors.

crate::i18n::catalog! {
    namespace = "encryption";
    err_locked;
    err_auth_failed;
    err_invalid_header;
    err_already_encrypted;
    err_not_encrypted;
    err_invalid_passphrase;
    err_passphrase_file;
    err_migration_failed;
    err_service_needs_passphrase_file;
    cli_prompt_passphrase;
    #[cfg(feature = "desktop")]
    unlock_title;
    #[cfg(feature = "desktop")]
    unlock_subtitle;
    #[cfg(feature = "desktop")]
    unlock_passphrase_label;
    #[cfg(feature = "desktop")]
    unlock_passphrase_placeholder;
    #[cfg(feature = "desktop")]
    unlock_button;
    #[cfg(feature = "desktop")]
    unlock_unlocking;
    #[cfg(feature = "desktop")]
    unlock_show;
    #[cfg(feature = "desktop")]
    unlock_hide;
    #[cfg(feature = "desktop")]
    unlock_open_dir;
    #[cfg(feature = "desktop")]
    unlock_close;
    #[cfg(feature = "desktop")]
    unlock_safety_note;
    #[cfg(feature = "desktop")]
    unlock_open_dir_failed;
    #[cfg(feature = "desktop")]
    section_title;
    #[cfg(feature = "desktop")]
    row_title;
    #[cfg(feature = "desktop")]
    row_summary;
    #[cfg(feature = "desktop")]
    status_encrypted;
    #[cfg(feature = "desktop")]
    status_unencrypted;
    #[cfg(feature = "desktop")]
    enable_button;
    #[cfg(feature = "desktop")]
    change_button;
    #[cfg(feature = "desktop")]
    disable_button;
    #[cfg(feature = "desktop")]
    enable_modal_title;
    #[cfg(feature = "desktop")]
    enable_modal_body;
    #[cfg(feature = "desktop")]
    change_modal_title;
    #[cfg(feature = "desktop")]
    change_modal_body;
    #[cfg(feature = "desktop")]
    disable_modal_title;
    #[cfg(feature = "desktop")]
    disable_modal_body;
    #[cfg(feature = "desktop")]
    current_passphrase_label;
    #[cfg(feature = "desktop")]
    current_passphrase_placeholder;
    #[cfg(feature = "desktop")]
    new_passphrase_label;
    #[cfg(feature = "desktop")]
    new_passphrase_placeholder;
    #[cfg(feature = "desktop")]
    confirm_passphrase_label;
    #[cfg(feature = "desktop")]
    confirm_passphrase_placeholder;
    #[cfg(feature = "desktop")]
    weak_hint;
    #[cfg(feature = "desktop")]
    mismatch_error;
    #[cfg(feature = "desktop")]
    empty_error;
    #[cfg(feature = "desktop")]
    too_long_error;
    #[cfg(feature = "desktop")]
    working;
    #[cfg(feature = "desktop")]
    cancel;
    #[cfg(feature = "desktop")]
    confirm_enable;
    #[cfg(feature = "desktop")]
    confirm_change;
    #[cfg(feature = "desktop")]
    confirm_disable;
    #[cfg(feature = "desktop")]
    enabled_toast;
    #[cfg(feature = "desktop")]
    changed_toast;
    #[cfg(feature = "desktop")]
    disabled_toast;
    #[cfg(feature = "desktop")]
    export_warning_title;
    #[cfg(feature = "desktop")]
    export_warning_body;
    #[cfg(feature = "desktop")]
    export_warning_confirm;
    #[cfg(feature = "desktop")]
    copy_warning_title;
    #[cfg(feature = "desktop")]
    copy_warning_body;
    #[cfg(feature = "desktop")]
    copy_warning_confirm;
}
