//! Texts for the IP information tool: manual lookup, own address, node exit and privacy notices.
//!
//! The result payload stays structured so changing language re-renders labels
//! without another network request. Provider names and user input are data,
//! never translation keys.

crate::i18n::catalog! {
    namespace = "ip_info";
    privacy_notice;
    section_lookup;
    lookup_hint;
    input_placeholder;
    lookup_button;
    lookup_busy;
    section_own;
    own_hint;
    own_button;
    section_nodes;
    nodes_hint;
    no_nodes;
    refresh_exits;
    refresh_exits_busy;
    refresh_one;
    col_status;
    state_idle;
    state_running;
    state_checked;
    section_result;
    result_ip;
    result_source;
    result_country;
    result_isp;
    result_unknown;
    result_private;
    result_private_detail;
    status_failed(text, code);
    err_invalid_ip;
    err_lookup_busy;
    err_no_provider;
    err_provider_timeout;
    err_provider_response;
    err_node_missing;
    err_node_unsupported_plain;
    err_node_tunnel;
    err_node_no_exit;
    batch_queued(count);
    exit_v4_only;
    exit_v6_only;
    server_ip(ip);
    err_queue_full;
    place_lan;
    place_loopback;
    place_reserved;
    place_pending;
    place_failed;
    isp_telecom;
    isp_unicom;
    isp_mobile;
    isp_broadnet;
    isp_cernet;
}
