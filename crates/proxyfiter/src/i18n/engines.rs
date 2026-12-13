//! Listener settings, confirmation prompts and manual PAC instructions.

crate::i18n::catalog! {
    selected = "Selected", "当前选择";
    use_mixed = "Use Mixed", "使用此引擎";
    enable_pac = "Enable manual PAC", "启用手动 PAC";
    stop = "Stop listener", "停止监听";
    start = "Start listener", "启动监听";
    listener(mode, address) = "{mode} at {address}", "{mode} · {address}";
    needs_consent = "Manual PAC needs your approval. Enable it below or switch to Mixed.", "尚未确认手动 PAC，请在下方启用，或切换回 Mixed。";
    manual_setup = "Configure each app to use HTTP CONNECT or SOCKS5. Loopback only. System proxy settings stay unchanged.", "请在应用中手动配置 HTTP CONNECT 或 SOCKS5。仅接受回环地址，不修改系统代理。";
    endpoint = "Loopback address and port (IPv4, IPv6 or localhost)", "回环地址与端口（支持 IPv4、IPv6 或 localhost）";
    discard = "Discard edits", "放弃编辑";
    review = "Review changes", "检查变更";
    confirm_action = "Confirm", "确认执行";
    stop_warning = "Stopping the listener will close all active connections.", "停止监听将断开当前连接。";
    pac_warning = "Serve a PAC URL on this loopback port while the listener runs? Enter it manually in an app that supports SOCKS5 PAC. System proxy settings stay unchanged.", "允许监听时在当前回环端口提供 PAC 地址？请手动配置支持 SOCKS5 PAC 的客户端，不会更改系统代理。";
    rebind_warning(address) = "Switch to {address}? Active connections may close.", "切换到 {address}，运行中的连接可能断开。";
    started = "Listener started.", "已启动监听";
    stopped = "Listener stopped.", "已停止监听";
    switched = "Switched to Mixed.", "已切换到 Mixed";
    pac_granted = "Manual PAC enabled. You can copy the URL when the listener is running.", "已允许手动 PAC，监听运行时可复制地址。";
    saved = "Listener settings saved.", "监听配置已保存";
    restored = "Restored the current listener address.", "已恢复当前监听地址";
    cancelled = "Action cancelled.", "已取消本次操作";
    no_change = "The listener address has not changed.", "监听地址没有变化";
    valid = "Valid address format. Port availability is checked when the listener binds.", "地址格式有效，绑定时将检查端口是否可用。";
    newer_draft = "Saved the address you confirmed. Review your newer edits before applying them.", "已保存上次确认的地址，当前输入已变化，请重新检查。";
    previous_failure(text, code) = "Last listener action failed: {text} ({code})", "上次监听操作失败：{text}（{code}）";
    status_changed = "Listener status changed. Review it and try again.", "监听状态已变化，请重新检查。";
    finish_input = "Finish composing the address before continuing.", "请先完成输入法编辑。";
    config_changed = "Settings changed. Check the address again.", "配置已变化，请重新检查地址。";
    review_expired = "The address or listener status changed. Review the change again.", "地址或监听状态已变化，请重新检查。";
    invalid_action = "This action is not available in the current listener state.", "当前监听状态不允许此操作。";
    unavailable = "This engine is unavailable.", "当前引擎不可用。";

    mixed_name = "Local Mixed proxy (HTTP CONNECT / SOCKS5)", "本地 Mixed 入站代理（HTTP CONNECT / SOCKS5）";
    pac_name = "Local proxy with a manual PAC URL", "本机代理 + 手动 PAC 地址";
    divert_name = "WinDivert driver for Windows", "Windows WinDivert 驱动";
    tun_name = "TUN virtual adapter", "TUN 虚拟网卡";
    callout_name = "Windows WFP callout redirection", "Windows WFP 回调重定向";
    firewall_name = "Windows WFP firewall", "Windows WFP 防火墙";
    nic_name = "System-wide adapter binding", "系统级网卡绑定";
    hook_name = "Windows Winsock hook", "Windows Winsock 钩子";
    local_detail = "Configure apps individually on loopback. Supports HTTP CONNECT, SOCKS5 TCP and UDP ASSOCIATE. Upstreams: HTTP CONNECT (TCP) or SOCKS5, both without authentication.", "仅限回环地址，需逐个配置应用。支持 HTTP CONNECT、SOCKS5 TCP 和 UDP ASSOCIATE。上游仅支持无认证 HTTP CONNECT（TCP）和 SOCKS5。";
    attribution = "On Windows, the TCP connection can help identify the app.", "Windows 可尝试通过 TCP 对端识别应用。";
    pac_detail = "Enter the local /proxy.pac URL in a client that supports SOCKS5 PAC. No system settings change.", "请在支持 SOCKS5 PAC 的客户端手动填写本机 /proxy.pac 地址，不会修改系统代理。";
    divert_detail = "No transparent proxying. No drivers are loaded and no system traffic is captured.", "未实现透明流量接管，不加载驱动或捕获系统流量。";
    tun_detail = "Virtual adapter routing is unavailable. No drivers are loaded or system routes changed.", "未实现虚拟网卡转发，不加载驱动或修改系统路由。";
    callout_detail = "System traffic redirection is unavailable. No drivers are loaded or system policies changed.", "未实现系统流量重定向，不加载驱动或修改系统策略。";
    firewall_detail = "Firewall management is unavailable. No filters are installed or changed.", "未实现系统防火墙规则管理，不安装或修改筛选器。";
    nic_detail = "No control over app sockets or system routes. On Windows, Mixed rules can select an outbound adapter. Relay connections close on exit.", "未接管应用套接字或系统路由。Windows 可在 Mixed 规则中指定出站网卡；退出时中继连接会关闭。";
    hook_detail = "No app interception. No DLLs are loaded into other processes, and no processes are modified.", "未实现应用接管，不会向其他进程加载 DLL 或修改其他进程。";

    pac_stale = "Listener status changed. Check that the selected mode is running.", "监听状态已变化，请先确认当前模式正在运行。";
    copied_script = "PAC script copied. Use it in a compatible app.", "已复制 PAC 脚本，请在兼容的客户端中使用。";
    copied_url = "Local PAC URL copied. System proxy settings are unchanged.", "已复制本机 PAC 地址，未修改系统代理。";
    url_usage = "Enter this URL in a local app that supports SOCKS5 PAC. It stops working if you switch to Mixed or stop the listener.", "请将此地址手动填入支持 SOCKS5 PAC 的本机客户端。切回 Mixed 或停止监听后，地址将不可用。";
    copy_url = "Copy PAC URL", "复制 PAC 地址";
    url_unavailable = "PAC URL unavailable", "PAC 地址不可用";
    check_address = "Check the loopback address and port in the listener settings.", "请在监听引擎页检查回环地址和端口。";
    script = "Local PAC script", "本机 PAC 脚本";
    script_usage = "Requires SOCKS5 PAC support. Copies only a script, not a URL. System settings stay unchanged. Copy it again after changing the port.", "需客户端支持 SOCKS5 PAC。仅复制脚本，不提供 URL 或修改系统设置。改端口后请重新复制。";
    copy_script = "Copy PAC script", "复制本机 PAC";
    local_pac = "Local PAC", "本机 PAC";
    pac_inactive = "Start the listener first. Mixed offers a static script. Manual PAC offers a local URL.", "请先启动监听。Mixed 可复制静态脚本，手动 PAC 模式可复制本机 URL。";
}
