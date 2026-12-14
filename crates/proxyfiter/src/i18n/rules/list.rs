//! Rule list styles: columns, cards, compact rows and flow tiles.
crate::i18n::catalog! {
    // Columns / common labels
    name = "Name", "名称";
    any = "Any", "任意";
    all = "All", "全部";
    unmatched = "Unmatched connections", "未命中的连接";
    enabled = "Enabled", "已启用";
    port = "Port", "端口";
    application = "Application", "应用";
    applications = "Applications", "应用程序";
    host = "Host", "主机";
    target_host = "Target host", "目标主机";
    action = "Action", "动作";
    protocol = "Protocol", "协议";
    hits = "Hits", "命中";
    all_protocols = "All protocols", "全部协议";
    default = "Default", "默认";
    or = "or", "或";
    all_of = "All of", "需同时满足";
    via(nic) = "via {nic}", "经 {nic}";
    hit_count(count) = "Hits · {count}", "命中 {count} 次";
    count_times(count) = "{count} times", "{count} 次";
    rule_position(position, name) = "#{position} · {name}", "#{position} · {name}";
    rule_state_summary(proto, state, hits) = "{proto} · {state} · hits {hits}", "{proto} · {state} · 命中 {hits} 次";
    enabled_state_action(state, action) = "{state} · {action}", "{state} · {action}";
    rule_hint(tip, name) = "{tip} rule {name}", "{tip}规则 {name}";

    // Disabled / editing markers
    disabled = "Disabled", "已停用";
    editing = "Editing", "编辑中";

    // Reorder
    up = "Up", "上移";
    down = "Down", "下移";
    up_one = "Move up one", "上移一位";
    down_one = "Move down one", "下移一位";
    first = "Already first", "已是第一条";
    last = "Already last", "已是最后一条";
    select_rule = "Select a rule first", "请先选中一条规则";
    need_draft = "Save or discard the current draft first", "请先保存或放弃当前草稿";
    clear_filter = "Clear the filter and search before reordering", "请清除筛选与搜索后调序";

    // Empty states
    no_matching_rules = "No rules match the current filter.", "没有符合当前筛选的规则。";
    no_rules_yet = "No rules yet. A new rule is placed first in evaluation order.", "还没有规则。新建规则后，它会按评估顺序排在最前。";

    // Styles
    classic = "Classic table", "经典表格";
    cards = "Cards", "卡片";
    compact = "Compact", "紧凑";
    flow = "Flow", "流程";

    // Flow style
    when = "When", "当";
    then = "then", "时";
    all_connections(proto) = "All connections ({proto})", "所有连接{proto}";
    all_connections_all = "All connections (all)", "所有连接（全部）";
    remaining = "All remaining connections", "其余所有连接";
    unmatched_down = "Unmatched ↓", "未命中 ↓";
    connects_to = " visiting ", " 访问";
    sends_on = " sending on", " 发起连接";
    of_port = " on port", " 的";
    port_suffix(port) = "{port} port", "{port} 端口";
    when_then(what, how) = "When {what}{how}", "当 {what}{how}时";
    protocol_suffix(proto) = "({proto})", "（{proto}）";

    // Compact style
    sep = " · ", " · ";
    sep_via = " · via ", " · 经 ";
}
