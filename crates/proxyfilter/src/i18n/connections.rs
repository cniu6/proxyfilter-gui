//! Current-session connection text. Rule and node names are never translation keys.
use crate::i18n::common;
use proxyfilter_core::RuleSource;

crate::i18n::catalog! {
    namespace = "connections";
    session(total);
    totals(active, closed, blocked, failed);
    snapshot(shown, count);
    private_direct;
    logs;
    log_limit(count);
    no_logs;
    no_matches;
    change_filter;
    no_details;
    hidden;
    empty;
    back;
    selected(label);
    filter(label);
    app_target;
    app;
    target;
    protocol_result;
    action_rule;
    result;
    traffic;
    duration;
    view;
    unknown_pid;
    hide;
    details;
    toggle(label, id);
    fields;
    active;
    closed;
    blocked;
    failed;
    milliseconds;
    seconds(value);
    minutes(min, sec);
    hours(hr, min);
    days(day, hr);
    less_than_one_ms;
    not_recorded;
    protocol_engine;
    action;
    rule_or_policy;
    setup;
    error;
    unknown_reason;
    direct_default;
    via_proxy(id);
    adaptive(count);
    invalid;
    udp_listener_loop;
    udp_upstream_loop;
    dns_type_blocked;
    invalid_dns;
    dns_loop;
    udp_non_unicast;
    udp_no_candidate;
    udp_missing_proxy;
    udp_unsupported_proxy;
    udp_policy;
    udp_limit;
    udp_guard;
    loop_guard;
    style_list;
    style_cards;
    style_compact;
    pause_refresh;
    resume_refresh;
    paused_badge;
    copy_row;
    copied_connection;
    search_placeholder;
    status_all;
    sort_default;
    sort_latest;
    sort_app;
    sort_target;
    sort_protocol;
    sort_rule;
    sort_state;
    sort_down;
    sort_up;
    sort_total;
    sort_duration;
    col_sent;
    col_recv;
    sort_label(mode);
    sort_asc;
    sort_desc;
    summary_footer(active, down_rate, up_rate, down_total, up_total);
    sent_short(size);
    recv_short(size);
    rule_route;
    copy_tip;
    pid_short(pid);
}

/// Re-render the decision in the selected language, without consulting current rules.
pub(crate) fn rule_name(source: RuleSource, name: &str) -> &str {
    match source {
        RuleSource::User => name,
        RuleSource::Default => common::default_rule(),
        RuleSource::Invalid => invalid(),
        RuleSource::UdpListenerLoop => udp_listener_loop(),
        RuleSource::UdpUpstreamLoop => udp_upstream_loop(),
        RuleSource::DnsTypeBlocked => dns_type_blocked(),
        RuleSource::InvalidDnsQuestion => invalid_dns(),
        RuleSource::DnsQuestionLoop => dns_loop(),
        RuleSource::UdpNonUnicast => udp_non_unicast(),
        RuleSource::UdpNoCandidate => udp_no_candidate(),
        RuleSource::UdpMissingProxy => udp_missing_proxy(),
        RuleSource::UdpUnsupportedProxy => udp_unsupported_proxy(),
        RuleSource::UdpPolicy => udp_policy(),
        RuleSource::UdpLimit => udp_limit(),
        RuleSource::UdpGuard => udp_guard(),
        RuleSource::LoopGuard => loop_guard(),
    }
}
