//! Upstream nodes, per-socket adapter choices and shared list actions.
//! User-supplied names are display data, never translation keys.
crate::i18n::catalog! {
    namespace = "nodes";
    add_node;
    upstreams;
    upstream_hint;
    no_nodes;
    socks_udp;
    socks_tcp;
    http_tcp;
    unsupported;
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
    members;
    selected_members_empty;
    available_members;
    set_active;
    fallback_direct;
    fallback_hint;
    max_latency;
    tolerance_ms;
    save_group;
    group_saved;
    group_deleted;
    group_empty_err;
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
    page_summary(total, page, pages);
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
    batch_move_up;
    batch_move_down;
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
    blocked_port(id);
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
    move_up_a11y(name);
    move_down_a11y(name);
    group_drop_a11y(name);
    select_row_a11y(name, kind, state);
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
    fn node_placeholders_and_pager_resolve_on_each_render() {
        let placeholder: fn() -> &'static str = host_placeholder;
        with_locale(Locale::En, || {
            assert!(placeholder().contains("Domain"));
            assert_eq!(page_summary(31, 2, 3), "Total: 31 · Page 2 of 3");
        });
        with_locale(Locale::Zh, || {
            assert!(placeholder().contains("域名"));
            assert_eq!(page_summary(31, 2, 3), "31 项 · 第 2 / 3 页");
        });
    }
}
