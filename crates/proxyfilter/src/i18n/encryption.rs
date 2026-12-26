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
    #[cfg(feature = "console")]
    unlock_title;
    #[cfg(feature = "console")]
    unlock_subtitle;
    #[cfg(feature = "console")]
    unlock_passphrase_label;
    #[cfg(feature = "console")]
    unlock_passphrase_placeholder;
    #[cfg(feature = "console")]
    unlock_button;
    #[cfg(feature = "console")]
    unlock_unlocking;
    #[cfg(feature = "console")]
    unlock_show;
    #[cfg(feature = "console")]
    unlock_hide;
    #[cfg(feature = "console")]
    unlock_open_dir;
    #[cfg(feature = "console")]
    unlock_close;
    #[cfg(feature = "console")]
    unlock_safety_note;
    #[cfg(feature = "console")]
    unlock_open_dir_failed;
    #[cfg(feature = "console")]
    section_title;
    #[cfg(feature = "console")]
    row_title;
    #[cfg(feature = "console")]
    row_summary;
    #[cfg(feature = "console")]
    status_encrypted;
    #[cfg(feature = "console")]
    status_unencrypted;
    #[cfg(feature = "console")]
    enable_button;
    #[cfg(feature = "console")]
    change_button;
    #[cfg(feature = "console")]
    disable_button;
    #[cfg(feature = "console")]
    enable_modal_title;
    #[cfg(feature = "console")]
    enable_modal_body;
    #[cfg(feature = "console")]
    change_modal_title;
    #[cfg(feature = "console")]
    change_modal_body;
    #[cfg(feature = "console")]
    disable_modal_title;
    #[cfg(feature = "console")]
    disable_modal_body;
    #[cfg(feature = "console")]
    current_passphrase_label;
    #[cfg(feature = "console")]
    current_passphrase_placeholder;
    #[cfg(feature = "console")]
    new_passphrase_label;
    #[cfg(feature = "console")]
    new_passphrase_placeholder;
    #[cfg(feature = "console")]
    confirm_passphrase_label;
    #[cfg(feature = "console")]
    confirm_passphrase_placeholder;
    #[cfg(feature = "console")]
    weak_hint;
    #[cfg(feature = "console")]
    mismatch_error;
    #[cfg(feature = "console")]
    empty_error;
    #[cfg(feature = "console")]
    too_long_error;
    #[cfg(feature = "console")]
    working;
    #[cfg(feature = "console")]
    cancel;
    #[cfg(feature = "console")]
    confirm_enable;
    #[cfg(feature = "console")]
    confirm_change;
    #[cfg(feature = "console")]
    confirm_disable;
    #[cfg(feature = "console")]
    enabled_toast;
    #[cfg(feature = "console")]
    changed_toast;
    #[cfg(feature = "console")]
    disabled_toast;
    #[cfg(feature = "console")]
    export_warning_title;
    #[cfg(feature = "console")]
    export_warning_body;
    #[cfg(feature = "console")]
    export_warning_confirm;
    #[cfg(feature = "console")]
    copy_warning_title;
    #[cfg(feature = "console")]
    copy_warning_body;
    #[cfg(feature = "console")]
    copy_warning_confirm;
}
