//! Localized saved-profile library, import review and inline forms.
//! Keep raw configurations, user names and paths out of previews; render only
//! counts, neutral action labels and catalog text in either language.

pub(crate) mod form;
pub(crate) mod ops;

crate::i18n::catalog! {
    namespace = "profiles";
    copied;
    empty_clipboard;
    ready;
    save_as;
    new_blank;
    refresh;
    current_badge;
    switch;
    copy;
    rename;
    corrupt_fallback;
    row_summary(nodes, rules, enabled, action);
    fallback_title;
    name_form_label;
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
    imported_as(name);
    switch_blocked;
    switched;
    switched_with_backup(name);
    modal_title;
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
    default_config;
    drag_reorder_hint;
    discard_title;
    discard_warning;
    delete_title;
    confirm_delete_named(name);
    file_dialog_unavailable;
    file_dialog_stale;
}
