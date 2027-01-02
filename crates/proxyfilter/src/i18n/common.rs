//! Reuse labels by meaning, rather than copying them into each page catalog.
use proxyfilter_core::TransportProtocol;

crate::i18n::catalog! {
    namespace = "common";
    cancel;
    delete;
    edit;
    all;
    direct;
    block;
    proxy;
    direct_nic;
    unknown_process;
    default_rule;
    port_error;
    hostname;
    port;
    profile_placeholder;
    theme_not_saved;
    chip_domain;
    tooltip_more(count);
    chip_suffix;
    chip_keyword;
    chip_cidr;
    chip_range;
    chip_wildcard;
    listener_placeholder;
    any_protocol;
    close;
    drag_reorder;
    remove;
    deselect_all;
    suggest_quick_fill(port);
    suggest_existing_nodes;
    suggest_common_hosts;
    suggest_common_ports;
    suggest_loopback_v4;
    suggest_localhost;
    suggest_loopback_v6;
    suggest_lan_gateway;
    suggest_private_net;
    suggest_domain_suffix;
    suggest_port_clash;
    suggest_port_xray_socks;
    suggest_port_xray_http;
    suggest_port_socks5;
    suggest_port_http_proxy;
    suggest_port_local_proxy;
    suggest_port_http;
    suggest_port_https;
    suggest_port_https_alt;
    suggest_port_clash_socks;
    suggest_port_clash_alt;
    suggest_port_debug_proxy;
    suggest_port_ss;
    suggest_port_l2tp;
    suggest_port_pptp;
    suggest_next_free;
    suggest_local_nic(name);
    suggest_common_listens;
    suggest_port_default;
    suggest_port_forward;
    suggest_common_dns;
    suggest_common_doh;
    suggest_global_dns;
    suggest_dns_cloudflare;
    suggest_dns_google;
    suggest_dns_ali;
    suggest_dns_dnspod;
    suggest_dns_quad9;
    suggest_dns_114;
    suggest_dns_ipv6;
    suggest_doh_ip;
    suggest_doh_domain;
    suggest_dns_port_default;
    suggest_dns_port_alt;
    suggest_dns_port_std;
    suggest_fakeip_pool_default;
    suggest_fakeip_pool_cgnat;
    suggest_fakeip_pool_private;
}

/// Protocol abbreviations are identifiers. The wildcard is a choice, not a protocol.
pub(crate) fn transport(protocol: TransportProtocol) -> &'static str {
    match protocol {
        TransportProtocol::Any => any_protocol(),
        other => other.label(),
    }
}
