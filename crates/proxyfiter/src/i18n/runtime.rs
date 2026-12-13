//! Runtime diagnostics contain no identifiers, addresses or free-form error strings.

crate::i18n::catalog! {
    data_lock = "Cannot lock the data directory. Check write access and close any other instance.", "无法锁定数据目录，请检查写权限或关闭其他实例。";
    config_read = "Cannot read the routing profile. Check the profile and its backup.", "读取配置失败，请检查主配置和备份。";
    config_invalid = "The routing profile is invalid. Review its settings.", "配置无效，请检查分流设置。";
    ledger_read = "Cannot read usage totals. Check the usage file and its backup.", "读取用量账本失败，请检查账本和备份。";
    config_create = "Cannot save the initial profile. Check write access.", "创建默认配置失败，请检查写权限。";
    config_restored = "Routing settings were recovered from a backup. Review the active rules.", "配置已从备份恢复，请核对当前生效的规则。";
    ledger_restored = "Usage totals were recovered from a backup.", "用量账本已从备份恢复。";
    engine_unknown = "The selected engine is unavailable in this build.", "当前版本无法使用所选引擎。";
    runtime_start = "Cannot start the background runtime.", "后台运行时启动失败。";
    stopping = "The application is closing.", "应用正在关闭。";
    busy = "An operation is in progress. Try again later.", "已有操作正在处理，请稍后重试。";
    stale = "The configuration has changed. Review it before submitting again.", "配置已变更，请重新核对后再提交。";
    task_stopped = "The operation stopped unexpectedly. Check the listener and settings.", "后台操作意外中止，请检查监听和配置状态。";
    reserve = "Cannot reserve the listener port. The previous settings are still active.", "无法预留监听端口，已保留旧配置。";
    save = "Cannot save the configuration. The previous settings are still active.", "配置保存失败，旧设置仍然生效。";
    activate = "Cannot activate the new settings. Check the previous listener.", "配置激活失败，请检查原监听状态。";
    restart = "Cannot restore the previous listener. Restart it manually.", "旧监听恢复失败，需手动重新启动。";
    rollback = "Cannot restore the previous file. Check the backup before restarting.", "磁盘回滚失败，重启前请检查备份。";
    cleanup = "Cannot release the pending listener. Check the port before retrying.", "释放候选监听失败，请检查端口后重试。";
    start = "Cannot start the listener. Check the address and whether the port is in use.", "启动监听失败，请检查地址和端口占用情况。";
    stop = "Cannot stop the listener completely. Check its status and retry.", "引擎未完全停止，请检查监听状态后重试。";
    no_pac = "Manual PAC is not confirmed. Enable it here or set manual_pac_enabled = true in the profile.", "未确认手动 PAC，不会启动。请在界面启用手动 PAC，或在配置中设置 manual_pac_enabled = true。";
    pac_invalid = "Manual PAC requires a valid loopback address and port.", "手动 PAC 需要有效的回环地址和端口。";
    unsupported = "This engine is not implemented and cannot be enabled.", "此引擎尚未实装，不能启用。";
    ledger_write = "Cannot save usage totals. Check write access and try again.", "累计用量保存失败，请检查写权限后重试。";
    ledger_job = "The usage writer stopped unexpectedly.", "用量写入线程异常停止。";
    listener_stopped = "The listener stopped unexpectedly.", "监听意外停止。";
    signal_error = "Cannot wait for the shutdown signal.", "等待关闭信号失败。";
    prefs_warning = "Preferences could not be read. Using a backup or defaults.", "偏好设置读取异常，已使用备份或默认值。";
    prefs_save = "Cannot save preferences. Check the file version, write access and retention period (1–90 days).", "偏好设置保存失败，请检查文件版本、写权限和保留天数（1 至 90 天）。";
    prefs_cleanup = "Preferences saved, but expired logs could not be removed.", "偏好设置已保存，但过期日志清理失败。";
    logs_clear = "Cannot clear application logs. Check access to the log directory.", "无法清理应用日志，请检查日志目录权限。";
    logs_unavailable = "Local error logging is unavailable. Check access to the log directory.", "本地错误日志不可用，请检查日志目录权限。";
    no_node = "The proxy node no longer exists.", "未找到代理节点。";
    probing = "Checking TCP reachability…", "TCP 检测中…";
    probe_busy = "A TCP check is already running for this node.", "节点正在检测中。";
    probe_full = "Too many TCP checks. Try again later.", "检测任务已满，请稍后重试。";
    reachable(ms) = "TCP reachable · {ms} ms", "TCP 可达 · {ms} ms";
    resolve = "Name resolution failed", "解析失败";
    self_loop = "Self-connection blocked", "已阻止自连接";
    socket = "Cannot create a TCP socket", "无法创建 TCP 套接字";
    bind = "Cannot bind the network interface", "网卡绑定失败";
    refused = "TCP connection failed", "TCP 连接失败";
    timeout = "TCP check timed out", "TCP 检测超时";
}
