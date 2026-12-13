//! Reuse labels by meaning, rather than copying them into each page catalog.
use proxyfiter_core::TransportProtocol;

crate::i18n::catalog! {
    save = "Save", "保存";
    cancel = "Cancel", "取消";
    delete = "Delete", "删除";
    edit = "Edit", "编辑";
    confirm = "Confirm", "确认";
    previous = "Previous", "上一页";
    next = "Next", "下一页";
    all = "All", "全部";
    direct = "Direct", "直连";
    block = "Block", "阻断";
    proxy = "Proxy", "代理";
    direct_nic = "Direct via interface", "指定网卡直连";
    unknown_process = "Unknown process", "未识别进程";
    default_rule = "Default policy", "默认兜底策略";
    not_running = "Not running", "未运行";
    no_data = "No data", "暂无数据";
    enabled = "Enabled", "已启用";
    disabled = "Disabled", "已停用";
    port_error = "Enter a whole number from 1 to 65535 for the port.", "端口必须是 1 至 65535 的整数";
    hostname = "Host or IP address", "域名或 IP 地址";
    protocol = "Protocol", "协议";
    name = "Name", "名称";
    port = "Port", "端口";
    actions = "Actions", "操作";
    close = "Close", "关闭";
    refresh = "Refresh", "刷新";
    copy = "Copy", "复制";
    yes = "Yes", "是";
    no = "No", "否";
    unknown = "Unknown", "未知";
    listener_placeholder = "Loopback address:port", "回环地址:端口";
    manual_pac = "Manual PAC", "手动 PAC";
    any_protocol = "Any", "任意";
}

/// Protocol abbreviations are identifiers. The wildcard is a choice, not a protocol.
pub(crate) fn transport(protocol: TransportProtocol) -> &'static str {
    match protocol {
        TransportProtocol::Any => any_protocol(),
        other => other.label(),
    }
}
