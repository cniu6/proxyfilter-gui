//! Upstream nodes, per-socket adapter choices and shared list actions.
//! User-supplied names are display data, never translation keys.
crate::i18n::catalog! {
    namespace = "nodes";
    add_node;
    upstream_hint;
    no_nodes;
    type_ss;
    type_ss_udp;
    not_probed;
    probe;
    editor;
    trust_hint;
    display_name;
    name_placeholder;
    host_placeholder;
    supports_udp;
    udp_hint;
    system_route;
    save_node;
    saved;
    name_error;
    host_error;
    protocol_error;
    missing_node;
    confirm_delete;
    node_deleted;
    rule_deleted;
    choose_adapter;
    hide_adapters;
    adapter_list_hidden;
    refreshed;
    none_available;
    adapter_error;
    bound_hidden(clear);
    bound_visible(name, clear);
    bound_missing(clear);
    online;
    unavailable;
    add_group;
    probe_all;
    probe_all_started(count);
    filter_all;
    filter_groups;
    filter_nodes;
    group_editor;
    group_hint;
    group_name;
    group_notes;
    strategy;
    strat_manual;
    strat_auto;
    strat_failover;
    strat_lb;
    strat_random;
    strategy_help;
    members;
    selected_members_empty;
    available_members;
    set_active;
    fallback_direct;
    fallback_hint;
    max_latency;
    tolerance_ms;
    latency_help;
    save_group;
    group_saved;
    group_deleted;
    group_empty_err;
    max_latency_error;
    tolerance_error;
    member_count(count);
    latency_ms(ms);
    resolved_direct;
    resolved_none;
    probe_group;
    no_groups_or_nodes;
    col_name;
    col_type;
    empty_title;
    table_summary(groups, nodes, online, total);
    table_hint;
    col_traffic;
    col_server;
    col_exit;
    refresh_servers;
    refresh_visible_exits;
    server_v4(address);
    server_v6(address);
    server_unknown;
    server_a11y(name, addresses);
    discard_node_title;
    discard_group_title;
    discard_warning;
    delete_node_title;
    delete_group_title;
    confirm_delete_named(name);
    select_all_visible;
    clear_selection;
    selected_count(count);
    batch_delete;
    batch_move_top;
    batch_move_bottom;
    add_to_group;
    choose_group;
    refresh_ips;
    refresh_ips_all;
    exit_ip_hint;
    exit_third_party_notice;
    exit_v4(address);
    exit_v6(address);
    exit_running;
    exit_failed;
    exit_unknown;
    blocked_delete_title;
    blocked_delete_hint;
    blocked_rule(name);
    blocked_default;
    blocked_group(name);
    blocked_port(name);
    blocked_chain(name);
    confirm_batch_delete(count);
    batch_deleted(count);
    ip_refresh_started(count);
    ip_refresh_failed;
    add_to_group_done(count);
    batch_moved(count);
    batch_applied;
    group_members_added;
    selection_stale;
    priority_hint;
    drag_to_group_hint;
    refresh_ips_a11y(name);
    group_drop_a11y(name);
    select_row_a11y(name, kind, state);
    tags_label;
    tags_placeholder;
    tags_error;
    ungrouped_nodes;
    latency_url;
    latency_url_hint;
    latency_url_save;
    latency_url_default;
    latency_url_saved;
    tcp_only_node;
    advanced;
    node_dns;
    node_dns_placeholder;
    node_dns_hint;
    node_dns_error;
    picker_open_node;
    picker_manage;
    picker_back(page);
    picker_choose;
    picker_done;
    picker_add_hop;
    picker_choose_members;
    picker_stale;
    picker_now(name);
    picker_chain_editor;
    udp_probing;
    udp_ok_full_cone(ms);
    udp_ok_symmetric(ms);
    udp_ok(ms);
    udp_timeout;
    udp_refused;
    udp_failed;
    udp_unsupported;
    udp_test_action;
    udp_tip_full_cone;
    udp_tip_symmetric;
    udp_tip_timeout;
}

/// A probe's round trip. Loopback and LAN nodes answer within a millisecond;
/// "0 ms" read like a failed probe.
pub(crate) fn measured(ms: u32) -> String {
    if ms == 0 {
        "<1 ms".to_owned()
    } else {
        latency_ms(ms)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::{with_locale, Locale};

    #[test]
    fn adapter_names_round_trip_but_collapsed_hints_never_include_them() {
        let name = "测试网卡 · Direct {clear}";
        for locale in [Locale::En, Locale::Zh] {
            with_locale(locale, || {
                let clear = system_route();
                assert!(bound_visible(name, clear).contains(name));
                for text in [bound_hidden(clear), bound_missing(clear)] {
                    assert!(text.contains(clear));
                    assert!(!text.contains(name));
                }
            });
        }
    }

    #[test]
    fn node_placeholders_resolve_on_each_render() {
        let placeholder: fn() -> &'static str = host_placeholder;
        with_locale(Locale::En, || {
            assert!(placeholder().contains("Domain"));
        });
        with_locale(Locale::Zh, || {
            assert!(placeholder().contains("域名"));
        });
    }
}

#[cfg(test)]
mod latency_tests {
    #[test]
    fn sub_millisecond_probes_do_not_read_as_zero() {
        assert_eq!(super::measured(0), "<1 ms");
        assert_eq!(super::measured(12), "12 ms");
    }
}
