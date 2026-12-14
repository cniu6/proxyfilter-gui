//! Mixed protection and reserved platform settings.
crate::i18n::catalog! {
    self_loop = "Self loop", "自身回环";
    tcp_burst = "TCP burst limit", "TCP 频次超限";
    dns_loop = "Repeated DNS limit", "DNS 重复超限";
    dns_type = "DNS type blocked", "DNS 类型受限";
    dns_malformed = "Malformed DNS", "DNS 格式错误";
    diagnostics_title = "Mixed protection · blocked this session", "Mixed 防护 · 本次运行拦截次数";
    diagnostics_summary = "Local HTTP CONNECT and SOCKS5 listener traffic only; manual PAC is included.", "仅处理接入本机监听的 HTTP CONNECT 和 SOCKS5 流量，手动 PAC 模式也适用。";
    detection_title = "Connection and DNS loop detection", "连接与 DNS 循环检测";
    detection_summary = "Self-listener and selected-upstream loops remain blocked even when frequency limits are disabled.", "即使关闭频次检测，仍会阻止连接回到自身监听端口或所选上游。";
    repeat_tcp = "Limit repeated TCP connections", "限制重复 TCP 连接";
    repeat_tcp_detail = "Count by target host and port; reject new connections after the limit.", "按目标主机和端口计数，超过上限后拒绝新连接。";
    repeat_dns = "Limit repeated DNS queries", "限制重复 DNS 查询";
    repeat_dns_detail = "Count by domain, query type and class without separating clients.", "按域名、查询类型和类别计数，不区分客户端。";
    window(secs) = "Window · {secs} s", "时间窗 · {secs} 秒";
    two_seconds = "2 s", "2 秒";
    five_seconds = "5 s", "5 秒";
    ten_seconds = "10 s", "10 秒";
    limit(count) = "Limit · {count}", "上限 · {count} 次";
    twenty = "20", "20 次";
    forty = "40", "40 次";
    eighty = "80", "80 次";
    shared_limit = "The two counters share thresholds and may over-block during bursts.", "两项共用阈值，分别计数。高并发时可能误拦。";
    dns_a_aaaa = "Proxy DNS allows only A and AAAA", "代理 DNS 仅允许 A 和 AAAA 查询";
    dns_a_aaaa_detail = "Only upstream-proxied queries are limited; direct queries are unaffected.", "仅限制经上游代理的查询，不限制直连查询类型。";
    dns_scope = "DNS checks cover TCP/UDP port 53 only, not DoH or DoT.", "DNS 检查仅覆盖 TCP / UDP 的 53 端口，不检查 DoH 或 DoT。";
    udp_title = "UDP and connection policy", "UDP 与连接策略";
    udp_summary = "UDP supports local SOCKS5 UDP ASSOCIATE only; the upstream must be an enabled unauthenticated SOCKS5 node.", "UDP 仅支持本机 SOCKS5 UDP ASSOCIATE。上游须为已启用 UDP 的无认证 SOCKS5 节点。";
    udp = "UDP", "UDP";
    direct_only = "Direct only", "仅直连";
    proxy_only = "Proxy only", "仅代理";
    disable_443 = "Block UDP:443", "阻止 UDP:443";
    block_all = "Block all UDP", "阻止全部 UDP";
    quic = "UDP 443 policy", "UDP 443 策略";
    drop_443 = "Drop UDP:443", "丢弃 UDP:443";
    route_hint = "Only the selected rule route is limited; it never falls back to direct. Port 443 must satisfy both policies; the port alone does not identify the protocol, and dropping UDP 443 only returns to TCP when the app retries. Idle timeout is at most 24 hours.", "只限制规则选定的路线，不会改为直连。443 端口须同时满足两项策略；端口本身不识别协议，丢弃 UDP 443 后是否回退 TCP 由应用决定。空闲超时最长 24 小时。";
    idle(secs) = "Idle timeout · {secs} s", "空闲超时 · {secs} 秒";
    sixty = "60 s", "60 秒";
    one_eighty = "180 s", "180 秒";
    three_hundred = "300 s", "300 秒";
    ipv6 = "Block IPv6 targets through an IPv4 proxy", "阻止通过 IPv4 代理访问 IPv6 地址";
    ipv6_detail = "Check explicitly specified IPv6 targets only; system dual-stack settings are unchanged.", "只检查明确指定的 IPv6 目标，不改变系统双栈设置。";
    direct_details = "Record direct details", "记录直连明细";
    direct_details_detail = "When disabled, new direct traffic still counts toward totals but keeps no connection or app details.", "关闭后，新的直连仍计入总量，但不保留连接和应用明细。";
    reserved_title = "System integration and reserved features", "系统集成与预留功能";
    reserved_summary = "This version does not write startup entries, system proxy settings or route tables.", "此版本不写入系统启动项、系统代理或路由表。";
    autostart = "Start at login (preference only)", "登录时启动（仅保存偏好）";
    autostart_detail = "This switch changes app configuration only; it does not register or start a system task.", "此开关只修改应用配置，不代表系统已注册或会自动启动。";
    reserved_one = "Not enabled: tray, system service, cross-user takeover, strict TUN routing, config encryption and HTTP compatibility.", "尚未启用：托盘、系统服务、跨用户接管、TUN 严格路由、配置加密及 HTTP 兼容选项。";
    reserved_two = "DNS takeover, FakeIP, bootstrap resolution and process exemptions are reserved configuration only.", "DNS 接管、FakeIP、引导解析和进程名豁免也仅为预留配置。";
    saved = "Advanced settings saved", "已保存高级设置";


    updated = "Mixed policy updated", "已更新 Mixed 策略";
}
