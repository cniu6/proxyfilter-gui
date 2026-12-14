//! Process and connection pickers used by rule drafts.
crate::i18n::catalog! {
    // Connection picker
    search_connections = "Search connections", "搜索连接";
    recent = "Recent connections", "最近连接";
    local_recent = "Recent connections from this app", "本程序最近连接";
    system_connections = "System connections", "系统连接";
    search_connections_placeholder = "Search app, address or port…", "搜索应用、地址或端口…";
    add_to_draft = "Add to draft", "加入草稿";
    create_rule = "Create a rule from this process", "用它新建规则";
    as_condition(term) = "Use as condition · {term}", "用作条件 · {term}";
    app_filter(term) = "App: {term}", "应用：{term}";
    target_filter(term) = "Target: {term}", "目标：{term}";
    port_filter(port) = "Port: {port}", "端口：{port}";
    protocol_prefix(proto) = "Protocol: {proto}", "协议：{proto}";
    unknown_process = "<Unknown process>", "<未知进程>";
    invalid_app_condition = "The application field contains content that cannot be parsed; nothing was appended. Fix it and try again.", "应用字段存在无法解析的内容，已跳过追加；请先修正再试。";
    invalid_condition = "A condition field contains content that cannot be parsed; nothing was appended. Fix it and try again.", "条件字段存在无法解析的内容，已跳过追加；请先修正再试。";
    appended_conditions(count) = "Added {count} conditions to the draft.", "已把 {count} 项条件加入草稿。";
    appended_processes(count) = "Added {count} process names to Applications.", "已把 {count} 个进程名加入应用程序。";
    added_apps(count) = "Add to applications ({count})", "加入应用程序（{count}）";

    // Connection rows / states
    established = "Established", "已建立";
    connecting = "Connecting", "连接中";
    closing = "Closing", "关闭中";
    listening = "Listening", "监听";
    other = "Other", "其他";
    single_process(name, endpoint) = "{name} · {endpoint}", "{name} · {endpoint}";
    system_process(name, target) = "{name} · {target}", "{name} · {target}";
    unidentifiable(count) = "{count} connections with unknown owning process.", "{count} 条连接无法识别所属进程。";
    only_established = "Established only", "仅已建立";
    exclude_loopback = "Exclude loopback", "排除回环";
    too_many_matches(count) = "Too many matches; only the first {count} are shown. Narrow with search.", "匹配过多，仅显示前 {count} 条；请用搜索缩小范围。";
    not_read = "Not read yet. Click \"System connections\" or \"Read again\" for a kernel snapshot.", "尚未读取。点击「系统连接」或「重新读取」获取一次内核快照。";
    no_recent = "No connection records in this run.", "本次运行还没有连接记录。";
    reading_system = "Reading system connections…", "正在读取系统连接…";
    no_system_matches = "No matching system connections.", "没有匹配的系统连接。";
    no_connection_matches = "No matching connection records.", "没有匹配的连接记录。";
    windows_only = "System connection enumeration is Windows-only.", "系统连接枚举仅支持 Windows 系统。";
    table_truncated = "The system connection table was truncated; the list may be incomplete.", "系统连接表已被系统截断，列表可能不完整。";
    read_failed(code) = "Could not read system connections. Check access and try again. ({code})", "无法读取系统连接，请检查权限后重试。（{code}）";

    // Process picker (editor)
    add_from_processes = "Add from processes", "从进程加入应用程序";
    reading_processes = "Reading processes…", "正在读取进程…";
    no_processes_available = "No processes available.", "暂无可选进程。";
    no_matching_processes = "No matching process names.", "没有匹配的进程名。";
}
