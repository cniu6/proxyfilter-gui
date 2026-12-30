//! Current-session connection text. Rule and node names are never translation keys.
use crate::i18n::common;
use proxyfilter_core::RuleSource;

crate::i18n::catalog! {
    namespace = "connections";
    totals(active, closed, blocked, failed);
    snapshot(shown, count);
    targets(count);
    mixed_rules;
    private_direct;
    logs;
    log_limit(count);
    no_logs;
    no_matches;
    change_filter;
    no_details;
    hidden;
    empty;
    app;
    target;
    action_rule;
    traffic;
    duration;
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
    reason_nic_missing;
    reason_nic_family;
    reason_refused;
    reason_timeout;
    reason_reset;
    reason_resolve;
    reason_proxy;
    reason_other;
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
    status_all;
    col_protocol;
    col_state;
    col_down;
    col_up;
    col_duration;
    close_detail;
    batch_select_all;
    batch_clear_selected;
    batch_copy;
    batch_copied(count);
    auto_clean_hint;
    history;
    history_ram_only;
    history_record;
    history_enable;
    history_ttl_minutes(n);
    history_ttl_hint;
    history_summary(used, max, count);
    history_evicted(count);
    history_clear;
    history_search_hint;
    history_off_empty;
    history_waiting;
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
