//! Process messages and CLI help. Option spellings are stable in both languages.

crate::i18n::catalog! {
    help = "ProxyFiterGUI\nproxyfiter [--data-dir DIR] [--minimized] [--headless [--run-for SECONDS]] [--service]\n--data-dir DIR      Use an isolated folder for profiles, usage totals, preferences and logs\n--minimized         Start the window minimized (used by Start with Windows)\n--headless          Run without a window. Press Ctrl+C in a console to stop\n--run-for SECONDS   Run headless for 1 to 86400 seconds, save usage totals and exit\n--service           Run under the Windows Service Control Manager\n-h, --help          Show this help without starting the listener", "ProxyFiterGUI\nproxyfiter [--data-dir 目录] [--minimized] [--headless [--run-for 秒数]] [--service]\n--data-dir 目录    指定独立的配置、用量、偏好和日志目录\n--minimized        以最小化窗口启动（开机自启使用）\n--headless         无窗口运行，按 Ctrl+C 停止（需要控制台）\n--run-for 秒数     无窗口运行 1 至 86400 秒后保存用量并退出\n--service          作为 Windows 服务在后台运行\n-h, --help         显示帮助，不启动监听";
    duplicate_dir = "Specify --data-dir only once.", "不能重复指定 --data-dir。";
    missing_dir = "Specify a directory after --data-dir.", "--data-dir 后需要指定目录。";
    duplicate_duration = "Specify --run-for only once.", "不能重复指定 --run-for。";
    invalid_duration = "--run-for requires a whole number from 1 to 86400 seconds.", "--run-for 需要 1 至 86400 之间的整数秒数。";
    headless_required = "--run-for requires --headless.", "--run-for 仅适用于 --headless 模式。";
    service_no_duration = "--run-for cannot be combined with --service.", "--service 模式下不能同时指定 --run-for。";
    unknown_option = "Unknown option. Use --help to see supported options.", "未知参数，请用 --help 查看支持的选项。";
    #[cfg(feature = "desktop")]
    startup_title = "ProxyFiterGUI could not start", "无法启动 ProxyFiterGUI";
    #[cfg(feature = "desktop")]
    startup_advice = "Check the data directory, profile and usage file. Close any other instance before retrying.", "请检查数据目录、配置与用量账本，确认没有其他实例占用后再重试。";
    #[cfg(feature = "desktop")]
    window_error = "Cannot open the application window. Check the display and try again.", "无法打开应用窗口，请检查显示环境后重试。";
}
