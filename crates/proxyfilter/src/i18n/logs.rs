//! Copying and saving the live log, and copying a message off a toast.
crate::i18n::catalog! {
    namespace = "logs";
    copy_all;
    copy_picked(n);
    export;
    clear_pick;
    copy_line;
    pick_hint(key);
    picked_hint(n);
    shown_limit(n);
    copied(n);
    exported(n);
    nothing;
    copy_text;
    text_copied;
    view_stream;
    view_grouped;
    stat_total;
    stat_errors;
    stat_warns;
    stat_info;
    folded_badge(n);
    folded_total(n);
    timeline_title;
    timeline_bucket(start, end, total, errors, warns, folded);
    top_apps_title;
    group_count(n);
    filter_this;
    clear_filters;
    filter_app(app);
    filter_group(name);
    filter_level(level);
    analysis_limit(n);
    group_hint;
    no_apps;
}
