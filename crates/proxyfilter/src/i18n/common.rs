//! Reuse labels by meaning, rather than copying them into each page catalog.
use proxyfilter_core::TransportProtocol;

crate::i18n::catalog! {
    namespace = "common";
    cancel;
    delete;
    edit;
    previous;
    next;
    all;
    direct;
    block;
    proxy;
    direct_nic;
    unknown_process;
    default_rule;
    no_data;
    port_error;
    hostname;
    protocol;
    port;
    profile_placeholder;
    style_not_saved;
    theme_not_saved;
    chip_domain;
    chip_suffix;
    chip_keyword;
    chip_cidr;
    chip_range;
    chip_wildcard;
    listener_placeholder;
    manual_pac;
    any_protocol;
}

/// Protocol abbreviations are identifiers. The wildcard is a choice, not a protocol.
pub(crate) fn transport(protocol: TransportProtocol) -> &'static str {
    match protocol {
        TransportProtocol::Any => any_protocol(),
        other => other.label(),
    }
}
