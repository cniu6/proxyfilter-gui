//! Port/socket lookup and offline network-tool catalogs. Technical tokens
//! (TCP, UDP, IPv4, IPv6, CIDR, PID, endpoints) are identifiers, not copy.
crate::i18n::catalog! {
    namespace = "port_lookup";
    title;
    subtitle;
    advanced;
    collapse;
    active_filters;
    query_protocol;
    query_direction;
    query_address;
    query_family;
    family_both;
    family_v4;
    family_v6;
    port_range;
    port_end_placeholder;
    query_process;
    query_pid;
    query_states;
    direction_local;
    direction_remote;
    address_placeholder;
    port_placeholder;
    process_placeholder;
    pid_placeholder;
    search_placeholder;
    port_hint;
    process_hint;
    pid_hint;
    both_protocols;
    unknown_owner;
    auto_refresh;
    frozen;
    freeze_on;
    freeze_off;
    refresh_now;
    refresh_hint(seconds);
    invalid_port;
    invalid_pid;
    range_end;
    state_note;
    copied(count);
    copy_selected;
    copy_all;
    select_all;
    clear_selected;
    selected(count);
    details;
    close_details;
    col_local;
    col_remote;
    col_process;
    col_pid;
    col_protocol;
    col_state;
    state_listen;
    state_established;
    state_active;
    state_udp;
    state_connecting;
    state_closing;
    state_other;
    row_count(shown, total);
    waiting;
    unavailable;
    no_matches;
    clear_filters;
    truncated;
    unknown_owners(count);
    snapshot_note;
    readonly_note;
    cidr_title;
    cidr_subtitle;
    cidr_input;
    cidr_placeholder;
    calculate;
    cidr_address;
    cidr_prefix;
    cidr_family;
    cidr_mask;
    cidr_wildcard;
    cidr_first;
    cidr_last;
    cidr_count;
    cidr_hosts;
    cidr_membership;
    cidr_membership_placeholder;
    cidr_inside;
    cidr_outside;
    endpoint_title;
    endpoint_subtitle;
    endpoint_input;
    endpoint_placeholder;
    endpoint_result;
    endpoint_converted;
    endpoint_unchanged;
    err_empty;
    err_malformed;
    err_reversed_range;
    err_host_bits;
    err_not_address;
    err_not_endpoint;
    offline_note;
}

/// Stable calculation error codes rendered by the current language.
pub(crate) fn calc_error(code: u8) -> &'static str {
    match code {
        0 => err_empty(),
        1 => err_malformed(),
        2 => err_host_bits(),
        3 => err_not_address(),
        4 => err_not_endpoint(),
        _ => err_malformed(),
    }
}
