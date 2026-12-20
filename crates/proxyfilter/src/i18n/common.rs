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
}

/// Protocol abbreviations are identifiers. The wildcard is a choice, not a protocol.
pub(crate) fn transport(protocol: TransportProtocol) -> &'static str {
    match protocol {
        TransportProtocol::Any => any_protocol(),
        other => other.label(),
    }
}
