//! Upstream nodes, per-socket adapter choices and shared list actions.
//! User-supplied names are display data, never translation keys.
crate::i18n::catalog! {
    add_node = "Add node", "添加节点";
    upstreams = "Upstream proxies", "上游代理";
    upstream_hint = "SOCKS5 and HTTP CONNECT without authentication. A TCP probe only checks the port.", "支持无认证 SOCKS5 和 HTTP CONNECT。TCP 探测只检查节点端口。";
    no_nodes = "No nodes yet. Add an upstream, then select it in a rule for an app or destination.", "尚未配置节点。先添加上游，再为应用或目标选择分流规则。";
    socks_udp = "SOCKS5 · TCP and UDP", "SOCKS5 · TCP 和 UDP";
    socks_tcp = "SOCKS5 · TCP only", "SOCKS5 · 仅 TCP";
    http_tcp = "HTTP CONNECT · TCP only", "HTTP CONNECT · 仅 TCP";
    unsupported = "Unsupported protocol", "当前不支持的协议";
    not_probed = "Not tested", "尚未探测";
    probe = "Probe", "探测";
    probe_requested = "TCP reachability probe requested.", "已请求 TCP 可达性探测";
    editor = "Node editor", "节点编辑";
    trust_hint = "Only add proxies you trust. Saving does not start a probe.", "保存不会发起探测；请仅添加你信任的代理。";
    display_name = "Display name", "显示名称";
    name_placeholder = "Node name", "节点名称";
    host_placeholder = "Domain or IP, no scheme", "域名或 IP，不含协议";
    supports_udp = "Node supports UDP", "节点支持 UDP";
    udp_hint = "The upstream must support UDP ASSOCIATE and the UDP policy must allow it.", "还需上游支持 UDP ASSOCIATE，并满足高级防护中的 UDP 策略。";
    system_route = "System default", "系统出口";
    save_node = "Save node", "保存节点";
    discard = "Discard edits", "放弃编辑";
    saved = "Node saved. Select this node in a routing rule to use it.", "节点已保存。需要代理的流量请在分流规则中指定此节点。";
    name_error = "Enter a node name without control characters.", "请填写节点名称，不要包含控制字符。";
    host_error = "Enter a domain or IP address without a scheme, credentials or port.", "请填写域名或 IP 地址，不要包含协议、凭据或端口。";
    protocol_error = "Choose SOCKS5 or HTTP CONNECT.", "请选择 SOCKS5 或 HTTP CONNECT 协议。";
    missing_node = "This node no longer exists. Discard your edits and select another node.", "原节点已不存在，请取消编辑并重新选择。";
    page_summary(total, page, pages) = "Total: {total} · Page {page} of {pages}", "{total} 项 · 第 {page} / {pages} 页";
    confirm_delete = "Confirm delete", "确认删除";
    node_deleted = "Node deleted.", "节点已删除";
    rule_deleted = "Rule deleted.", "规则已删除";
    choose_adapter = "Choose adapter", "选择网卡";
    hide_adapters = "Hide adapters", "收起网卡";
    adapter_list_hidden = "Adapters hidden. Your selection is unchanged.", "已收起网卡列表，保留原有选择。";
    refreshed = "Local adapters updated.", "已更新本机网卡列表";
    none_available = "No available adapters found.", "当前未读取到可用网卡";
    adapter_error = "Could not list local adapters. This feature requires Windows.", "无法读取本机网卡列表。此功能仅支持 Windows。";
    bound_hidden(clear) = "Adapter selected. Expand to check it, or choose “{clear}” to clear the binding.", "已指定网卡 · 展开可检查接口，选择“{clear}”可清除绑定";
    bound_visible(name, clear) = "Adapter: {name} · Choose “{clear}” to clear the binding.", "指定网卡 · {name} · 选择“{clear}”可清除绑定";
    bound_missing(clear) = "Selected adapter unavailable. Connections fail if binding fails. Select another adapter or choose “{clear}” to clear the binding.", "已选网卡不可用，绑定失败会拒绝连接。请重新选择，或选择“{clear}”清除绑定。";
    refresh_adapters = "Refresh adapters", "刷新网卡";
    adapter_title = "Per-connection routing", "按连接指定出口";
    adapter_hint = "Windows only. Applies to new Mixed connections. Failed bindings reject the connection. System routes stay unchanged.", "仅 Windows。对接入 Mixed 的新连接生效；绑定失败会拒绝连接，不改系统路由。";
    adapter_scope = "For direct traffic, select an adapter in the rule. For a proxy, select it in the node. Connections end when the app exits.", "网卡直连在分流规则中指定；上游代理的出口请在节点中设置。程序退出后连接不会保留。";
    legacy(count) = "Legacy adapter settings kept: {count}. No system changes were made. Update routing rules to use current adapters.", "保留了 {count} 项旧版网卡偏好，未写入系统。请按当前网卡重新设置分流规则。";
    adapter_privacy = "Choose “Refresh adapters” to show local names and addresses. Leaving this page hides the list.", "点击“刷新网卡”读取本机接口名称和地址。离开本页会收起列表。";
    online = "Online", "在线";
    unavailable = "Unavailable", "不可用";
    new_direct_rule = "New direct rule", "新建直连规则";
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
