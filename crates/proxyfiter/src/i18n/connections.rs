//! Current-session connection text. Rule and node names are never translation keys.
use crate::i18n::common;
use proxyfiter_core::RuleSource;

crate::i18n::catalog! {
    session(total) = "This session · {total} total", "本次运行 · 共 {total} 条";
    totals(active, closed, blocked, failed) = "Active {active} · Closed {closed} · Blocked {blocked} · Failed {failed}", "活跃 {active}   ·   已关闭 {closed}   ·   已阻断 {blocked}   ·   失败 {failed}";
    snapshot(shown, count) = "Showing {shown} of {count} · Active first", "当前快照 {shown} / {count} 条 · 活跃优先";
    private_direct = "New direct connections count toward totals only. No details or app usage are recorded.", "新直连只计入汇总，不记录连接详情和应用用量。";
    logs = "Text log", "文本日志";
    log_limit(count) = "First {count} matches · UTC", "当前筛选前 {count} 条 · 时间为 UTC";
    no_logs = "No entries yet", "暂无日志";
    no_matches = "No connections match this protocol", "当前协议没有匹配记录";
    change_filter = "Select All to see other connections in this snapshot.", "选择「全部」查看快照中的其他连接。";
    no_details = "No details to display", "暂无可显示的明细";
    hidden = "New direct connections are hidden but still count toward totals.", "新直连已隐藏，汇总仍包含这些连接。";
    empty = "No connections yet", "暂无连接记录";
    back = "Back to list", "返回列表";
    selected(label) = "Selected: {label}", "已选择 {label}";
    filter(label) = "Filter by {label}", "筛选 {label}";
    app_target = "App / Target", "应用 / 目标";
    app = "App", "应用";
    target = "Target", "目标";
    protocol_result = "Protocol / State", "协议 / 结果";
    action_rule = "Action / Rule", "动作 / 规则";
    result = "State", "结果";
    traffic = "Down / Up", "下行 / 上行";
    duration = "Duration", "持续时长";
    view = "View", "查看";
    unknown_pid = "Unknown PID", "PID 未知";
    hide = "Hide", "收起";
    details = "Details", "详情";
    toggle(label, id) = "{label}: connection {id}", "{label}：连接 {id} 的已记录内容";
    fields = "Recorded details · Up to 512 bytes per text field", "已记录内容 · 每个文本字段最多 512 字节";
    active = "Active", "活跃";
    closed = "Closed", "已关闭";
    blocked = "Blocked", "已阻断";
    failed = "Failed", "失败";
    milliseconds = "ms", "ms";
    seconds(value) = "{value} s", "{value} 秒";
    minutes(min, sec) = "{min}m {sec}s", "{min}分{sec}秒";
    hours(hr, min) = "{hr}h {min}m", "{hr}时{min}分";
    days(day, hr) = "{day}d {hr}h", "{day}天{hr}时";
    less_than_one_ms = "Not recorded or under 1 ms", "未记录或不足 1 ms";
    not_recorded = "Not recorded", "未记录";
    protocol_engine = "Protocol / Engine", "协议 / 引擎";
    action = "Action", "动作";
    rule_or_policy = "Rule / Policy", "规则或策略说明";
    setup = "Setup time", "建立耗时";
    error = "Reason", "失败原因";
    unknown_reason = "No reason recorded", "未记录具体原因";
    direct_default = "Direct (default interface)", "直连 (默认网卡)";
    via_proxy(id) = "Proxy → {id}", "代理 -> {id}";
    adaptive(count) = "Adaptive (nodes: {count})", "自适应优选 ({count} 节点)";
    invalid = "Blocked: invalid rules", "规则配置无效，已阻断";
    udp_listener_loop = "UDP loop to local listener", "UDP 本机端口环回";
    udp_upstream_loop = "UDP upstream loop", "UDP 上游环回";
    dns_type_blocked = "DNS query type blocked", "DNS 查询类型被阻止";
    invalid_dns = "Invalid DNS query", "DNS 查询无效";
    dns_loop = "Repeated DNS query", "DNS 重复查询";
    udp_non_unicast = "UDP destination rejected by the unicast policy", "UDP 目标不符合单播地址策略";
    udp_no_candidate = "No node selected for UDP", "UDP 分组未选出节点";
    udp_missing_proxy = "UDP proxy node not found", "UDP 代理节点不存在";
    udp_unsupported_proxy = "UDP requires a SOCKS5 node with UDP enabled and no authentication", "UDP 仅支持已启用 UDP 的无认证 SOCKS5 节点";
    udp_policy = "Blocked by UDP / QUIC policy", "UDP / QUIC 策略限制";
    udp_limit = "UDP destination limit reached", "UDP 目标数达到上限";
    udp_guard = "Blocked by UDP protection", "UDP 防护已阻断";
}

/// Re-render the decision in the selected language, without consulting current rules.
pub(crate) fn rule_name(source: RuleSource, name: &str) -> &str {
    match source {
        RuleSource::User => name,
        RuleSource::Default => common::default_rule(),
        RuleSource::Invalid => invalid(),
        RuleSource::UdpListenerLoop => udp_listener_loop(),
        RuleSource::UdpUpstreamLoop => udp_upstream_loop(),
        RuleSource::DnsTypeBlocked => dns_type_blocked(),
        RuleSource::InvalidDnsQuestion => invalid_dns(),
        RuleSource::DnsQuestionLoop => dns_loop(),
        RuleSource::UdpNonUnicast => udp_non_unicast(),
        RuleSource::UdpNoCandidate => udp_no_candidate(),
        RuleSource::UdpMissingProxy => udp_missing_proxy(),
        RuleSource::UdpUnsupportedProxy => udp_unsupported_proxy(),
        RuleSource::UdpPolicy => udp_policy(),
        RuleSource::UdpLimit => udp_limit(),
        RuleSource::UdpGuard => udp_guard(),
    }
}
