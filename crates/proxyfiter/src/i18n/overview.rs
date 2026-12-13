//! Rates, route totals and rankings. IEC and SI symbols are shared in both locales.
crate::i18n::catalog! {
    sampling = "Waiting", "待采样";
    download = "Download", "实时下行";
    upload = "Upload", "实时上行";
    total_down(bytes) = "Total down: {bytes}", "累计下行 {bytes}";
    total_up(bytes) = "Total up: {bytes}", "累计上行 {bytes}";
    active = "Active connections", "活跃连接";
    session_total(count) = "This session: {count}", "本次运行共 {count} 条";
    awaiting_data = "Waiting for the first sample", "等待首次采样";
    one_sample = "One sample received. Waiting for the next one.", "收到首个样本，等待下一次采样";
    idle = "No traffic during this period", "采样期间没有转发流量";
    by_route = "Speed by route", "分流速率";
    period(count) = "Recent samples: {count} · Both directions", "最近 {count} 次采样 · 上下行合计";
    listener_help = "Start the listener and connect a client to its local address using HTTP CONNECT or SOCKS5.", "确认监听已启动，再让客户端通过 HTTP CONNECT 或 SOCKS5 接入本机地址。";
    listener_settings = "Listener settings", "查看监听设置";
    unavailable = "Unavailable", "不可用";
    memory(bytes) = "Resident memory: {bytes}", "进程驻留内存 {bytes}";
    rule_time(duration) = "Average rule match: {duration}", "平均规则匹配耗时 {duration}";
    traffic = "Total traffic", "累计流量";
    traffic_help = "By forwarding route", "按实际转发路径统计";
    unclassified = "Unclassified", "未分类";
    directions(down, up) = "Down {down} · Up {up}", "下行 {down}   ·   上行 {up}";
    other_apps = "Other apps (combined)", "其他应用（合并统计）";
    other_nodes = "Other nodes (combined)", "其他节点（合并统计）";
    apps = "App totals", "应用累计";
    no_app_usage = "No traffic attributed to an app yet", "暂无可归属到应用的流量";
    direct_privacy = "New direct traffic counts toward totals only, not app usage.", "新直连仅计入总量，不按应用记录。";
    nodes = "Node totals", "节点累计";
    no_node_usage = "No traffic through proxy nodes yet", "暂无通过代理节点转发的流量";
    ranking(limit) = "Top {limit} by total bytes · Bars relative to #1", "按上下行合计取前 {limit} 项 · 条长相对首项";
    total_label(label, total) = "{label}, total {total}", "{label}，累计 {total}";
}
