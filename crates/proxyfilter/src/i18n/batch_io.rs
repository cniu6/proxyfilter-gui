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
}
