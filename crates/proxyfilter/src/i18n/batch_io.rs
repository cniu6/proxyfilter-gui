//! Direct clipboard copy/paste batch import and export for Rules and Proxies.
crate::i18n::catalog! {
    namespace = "batch_io";
    copy_export;
    copy_selected;
    paste_import;
    title_rules;
    title_proxies;
    paste_clipboard;
    clear;
    mode_append;
    mode_replace;
    paste_hint;
    clipboard_empty;
    nothing_to_copy;
    apply;
    copied_rules(count);
    copied_proxies(count);
    imported_rules(count);
    imported_proxies(count);
    summary_rules(rules, groups, tags);
    summary_proxies(nodes, groups, chains);
    import_button;
    export_button;
    all_section;
    all_title;
    all_summary;
    all_export;
    all_import;
    all_confirm_title;
    all_confirm_body(nodes, groups, chains, rules, profiles);
    all_confirm_listen(listen, ports);
    all_confirm_autostart;
    all_confirm_adapters(count);
    all_confirm_apply;
    all_imported;
}
