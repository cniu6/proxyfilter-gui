//! Language and local diagnostic settings. User data and paths never enter this catalog.
crate::i18n::catalog! {
    language = "Language", "语言";
    language_summary = "Choose the display language for this app.", "选择此应用的显示语言。";
    follow_system = "Follow system", "跟随系统";
    simplified_chinese = "简体中文", "简体中文";
    english = "English", "English";
    active_language(name) = "Active language: {name}", "当前语言：{name}";
    system_language = "System language", "系统语言";
    diagnostics = "Diagnostics", "诊断日志";
    diagnostics_summary = "Safe local journal for startup and operation codes.", "仅记录启动与操作编号的本地安全日志。";
    available = "Available", "可用";
    unavailable = "Unavailable; retry after storage is restored.", "当前不可用；存储恢复后可重试。";
    log_location_default = "Stored under the app data directory.", "保存在应用数据目录下。";
    log_location_custom = "Stored under the selected data directory.", "保存在所选数据目录下。";
    retention = "Retention", "保留时间";
    retention_summary = "Choose how long safe diagnostic entries remain.", "选择安全诊断条目的保留时间。";
    days(n) = "{n} days", "{n} 天";
    size_limit = "At most 1 MiB per file and 8 MiB in total.", "单文件最多 1 MiB，总计最多 8 MiB。";
    privacy = "No credentials, paths, traffic contents or raw error text are recorded.", "不会记录凭据、路径、流量内容或原始错误文本。";
    clear_logs = "Clear diagnostic logs", "清除诊断日志";
    clear_logs_confirm = "Clear logs now? This cannot be undone.", "现在清除日志？此操作不可撤销。";
    clear_logs_again = "Click again to confirm", "再次点击确认清除";
    saved = "Settings saved", "设置已保存";
    cleared = "Diagnostic logs cleared", "诊断日志已清除";
    save_failed = "Settings could not be saved", "设置保存失败";
    clear_failed = "Diagnostic logs could not be cleared", "诊断日志清除失败";
}
