//! Engine and profile switch bars above the rules list.
crate::i18n::catalog! {
    start_listening = "Start listening", "启动监听";
    stop_listening = "Stop listening", "停止监听";
    stop_warning = "Stopping the listener will disconnect current connections.", "停止监听将断开当前连接。";
    switch_engine = "Switch engine", "切换核心方案";
    manage_engines = "Manage listeners…", "管理监听引擎…";
    engine_switched = "Engine switched", "引擎已切换";
    engine_not_implemented = "This engine is not implemented", "当前核心尚未实现";
    engine_reserved = "Reserved (unavailable)", "预留（不可用）";
    listen_started = "Listening started", "已启动监听";
    listen_stopped = "Listening stopped", "已停止监听";
    confirm_action = "Confirm", "确认执行";
    cancel = "Cancel", "取消";
    manage_profiles = "Manage profiles…", "管理配置档案…";
    save_as_profile = "Save current as a new profile…", "保存当前为新档案…";
    profile_switch_hint = "Switch profiles; save unsaved config as a new profile first", "切换配置档案；未归档配置可先保存为新档案";
    profile_save_hint = "Save or discard the current edit before saving a profile", "请先保存或放弃当前编辑，再保存配置档案";
    unarchived = "Unarchived config", "未归档配置";
    never_saved = "Not saved as a profile yet", "尚未保存为档案";
    profile_list_long = "Too many profiles. Manage them on the Profiles page.", "列表过长，请前往「配置管理」处理";
    profile_list_long_short = "(list too long)", "（列表过长）";
    no_profiles = "No profiles yet. Create one on the Profiles page.", "暂无配置档案，请前往「配置管理」创建";
    profile_reason(name, reason) = "{name} · {reason}", "{name} · {reason}";
    unmatched_arrow = "Unmatched →", "未命中 →";
}
