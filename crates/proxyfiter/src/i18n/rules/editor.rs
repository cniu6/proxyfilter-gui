//! Rule editor: sections, pickers, validation hints and field helpers.
crate::i18n::catalog! {
    // Section plan
    basic = "Basic", "基本";
    applications = "Applications", "应用程序";
    target_host = "Target host", "目标主机";
    target_port = "Target port", "目标端口";
    protocol_and_action = "Protocol & action", "协议与动作";
    action = "Action", "动作";
    name_hint = "Name and enabled state; new rules can choose an insert position.", "名称与启用状态；新建规则可选择插入位置。";
    app_hint = "Process names or full paths, separated by semicolons; leave blank for any application.", "进程名或完整路径，; 分隔；留空匹配任意应用。";
    host_hint = "Domains or IPs/CIDRs, separated by semicolons; a domain or address match is enough.", "域名或 IP/网段，; 分隔；域名与地址任一命中即匹配。";
    port_hint = "Ports or ranges such as 8000-9000, separated by semicolons; leave blank for any port.", "端口或范围如 8000-9000，; 分隔；留空匹配任意端口。";
    protocol_hint = "Choose the transport protocol and traffic direction; TCP and UDP can use separate actions.", "选择匹配的传输协议与流量去向；可按 TCP/UDP 分别处理。";
    default_action_hint = "This action runs when no rule matches. Configure the proxy egress on the Proxies page.", "没有规则命中时执行此动作。默认动作的代理出口请在节点里设置。";
    proxy_core = "Proxy core", "代理核心";

    // Basic section
    rule_name = "Rule name", "规则名称";
    enabled_switch = "Enable this rule", "启用此规则";
    disabled_hint = "Disabling keeps the rule in the list but excludes it from matching.", "关闭后规则保留在列表中但不参与匹配。";
    insert_position = "Insert position", "插入位置";
    position_summary(position, total) = "Rule {position} of {total}", "第 {position} / {total} 条";
    after_selected = "Right after selected", "紧随选中";
    clone_hint = "Copy · inserted right after the original on save", "副本规则 · 保存后紧随原规则";
    move_hint = "Use the up/down arrows to reorder; saving does not change position.", "在列表中用上移/下移调整顺序，保存不改变位置。";
    select_first = "Select a rule in the list first", "先在列表中选中一条规则";
    top = "Move to top", "置顶";
    bottom = "Move to bottom", "置底";

    // Applications section
    any_app_hint = "Leave blank for any application.", "留空表示任意应用。";

    // Hosts section
    any_host_hint = "Leave blank for any host.", "留空表示任意主机。";
    host_match_all_hint = "Domains and addresses must both match, so this rule usually matches nothing.", "此规则的域名与地址需同时满足，通常不会命中。";
    match_any_mode = "Match any", "改为任一匹配";
    match_any_done = "Switched to match-any. Takes effect after saving.", "已改为任一匹配，保存后生效。";

    // Ports section
    common_ports = "Common ports", "常用端口";
    any_port_hint = "Leave blank for any port.", "留空表示任意端口。";

    // Chips
    last_save(reason) = "Last save · {reason}", "上次保存 · {reason}";
    chip_label(text, detail) = "「{text}」{detail}", "「{text}」{detail}";

    // Protocol & action
    protocol = "Protocol", "协议";
    tcp_only = "TCP only", "仅 TCP";
    udp_only = "UDP only", "仅 UDP";
    keep_original(value) = "Keep existing value: {value}", "保留原值：{value}";
    proto_cleared_udp = "Protocol is no longer TCP+UDP; the separate UDP action was cleared.", "协议不再是 TCP+UDP，已清除 UDP 分设动作。";
    split_nic_warning = "This rule binds different adapters for TCP and UDP; the UI cannot show both. Saving keeps the original setting. Change the action or adapter to recalculate.", "此规则的 TCP 与 UDP 动作绑定了不同网卡，当前界面无法同时表达；保存将保留原设置。修改动作或网卡后重新计算。";
    udp_action = "UDP / QUIC action", "UDP / QUIC 动作";
    udp_separate = "Use a different UDP action", "UDP 使用不同动作";
    udp_only_hint = "Only TCP+UDP rules support a separate UDP action; when off, UDP shares the TCP action.", "仅 TCP+UDP 规则可用；关闭后 UDP 与 TCP 使用相同动作。";

    // Action kinds
    direct = "Direct", "直连";
    block = "Block", "阻断";
    proxy = "Proxy", "代理";
    adaptive = "Adaptive group", "自适应组";

    // Node picker
    no_upstreams = "No upstreams yet. Add one on the Proxies page, then return to keep this draft.", "暂无上游。可前往“代理节点”添加，返回时保留本次编辑。";
    proxy_nodes = "Proxy nodes", "代理节点";
    udp_upstream_nodes = "UDP / QUIC upstream nodes", "UDP / QUIC 上游节点";
    udp_node_hint = "Only unauthenticated SOCKS5 upstreams with UDP enabled are supported; greyed nodes are unavailable.", "引擎只支持已启用 UDP 的无认证 SOCKS5 上游；灰显节点不可选。";
    unprobed = "Unprobed", "未探测";

    // NIC picker
    egress_nic = "Egress adapter", "出口网卡";
    select_nic = "Select adapter", "指定网卡";
    system_default = "System default", "系统默认";
    online = "Online", "在线";
    unavailable = "Unavailable", "不可用";
    nic_read_hint = "Click \"Select adapter\" to read local interfaces; leaving the page collapses the list.", "点击「选择网卡」读取本机接口；离开页面会收起列表。";
    nic_fail_hint = "When the adapter is unavailable, the connection is rejected instead of falling back to the system default.", "网卡不可用时拒绝连接，不会回退到系统默认出口。";
    block_nic_hint = "Block does not use an egress adapter; direct or proxy actions can specify one here.", "阻断动作不使用出口网卡；直连或代理时可在此指定。";
    nic_state(name, state) = "{name} · {state}", "{name} · {state}";

    // Adaptive group
    candidate_nodes = "Candidate nodes (multiple)", "候选节点（可多选）";
    latency_limit = "Latency limit (ms, >0)", "延迟上限（毫秒，>0）";
    allow_fallback = "Allow direct fallback", "允许回退直连";
    fallback_hint = "Fallback is allowed only when at least one candidate was probed and all failed or timed out; unprobed or unknown candidates never fall back.", "仅当至少一个候选已测且全部失败/超限时才允许；未测或未知不会回退直连。";
    ineligible_candidates(ineligible) = "{ineligible} saved candidates do not meet UDP upstream requirements and are kept on save.", "{ineligible} 个已存候选不符合 UDP 上游要求，保存时会保留。";
}
