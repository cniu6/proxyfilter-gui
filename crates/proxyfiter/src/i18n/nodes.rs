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
    probe_requested;
    editor;
    trust_hint;
    display_name;
    name_placeholder;
    host_placeholder;
    supports_udp;
    udp_hint;
    system_route;
    save_node;
    discard;
    saved;
    name_error;
    host_error;
    protocol_error;
    missing_node;
    page_summary(total, page, pages);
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
    refresh_adapters;
    adapter_title;
    adapter_hint;
    adapter_scope;
    legacy(count);
    adapter_privacy;
    online;
    unavailable;
    new_direct_rule;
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
