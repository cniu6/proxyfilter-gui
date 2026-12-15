//! Rates, route totals and rankings. IEC and SI symbols are shared in both locales.
crate::i18n::catalog! {
    namespace = "overview";
    sampling;
    download;
    upload;
    total_down(bytes);
    total_up(bytes);
    active;
    session_total(count);
    awaiting_data;
    one_sample;
    idle;
    by_route;
    period(count);
    listener_help;
    listener_settings;
    unavailable;
    memory(bytes);
    rule_time(duration);
    traffic;
    traffic_help;
    unclassified;
    directions(down, up);
    other_apps;
    other_nodes;
    apps;
    no_app_usage;
    direct_privacy;
    nodes;
    no_node_usage;
    ranking(limit);
    total_label(label, total);
    proxy_share;
    proxy_share_sub(proxy, total);
    rule_eval_kpi;
    rule_eval_blocked(count);
}
