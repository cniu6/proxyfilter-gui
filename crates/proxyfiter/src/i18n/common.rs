//! Reuse labels by meaning, rather than copying them into each page catalog.
use proxyfiter_core::TransportProtocol;

crate::i18n::catalog! {
    cancel = "Cancel", "取消";
    delete = "Delete", "删除";
    edit = "Edit", "编辑";
    previous = "Previous", "上一页";
    next = "Next", "下一页";
    all = "All", "全部";
    direct = "Direct", "直连";
    block = "Block", "阻断";
    proxy = "Proxy", "代理";
    direct_nic = "Direct via interface", "指定网卡直连";
    unknown_process = "Unknown process", "未识别进程";
    default_rule = "Default policy", "默认兜底策略";
    no_data = "No data", "暂无数据";
    port_error = "Enter a whole number from 1 to 65535 for the port.", "端口必须是 1 至 65535 的整数";
    hostname = "Host or IP address", "域名或 IP 地址";
    protocol = "Protocol", "协议";
    port = "Port", "端口";
    profile_placeholder = "Profile name", "档案名称";
    style_not_saved = "The layout changed but could not be saved. Check write access.", "已切换布局，但未能保存界面偏好。请检查写入权限。";
    theme_not_saved = "The theme changed but could not be saved. Check write access.", "已切换主题，但未能保存界面偏好。请检查写入权限。";
    chip_domain = "D", "域";
    chip_suffix = "S", "缀";
    chip_keyword = "K", "键";
    chip_cidr = "C", "段";
    chip_range = "R", "围";
    chip_wildcard = "W", "配";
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
