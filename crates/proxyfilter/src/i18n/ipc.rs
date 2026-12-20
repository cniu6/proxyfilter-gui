//! Control channel between the desktop window and a background instance.

crate::i18n::catalog! {
    namespace = "ipc";
    unreachable;
    timeout;
    protocol;
    version;
    peer_rejected;
    failed;
    busy;
    bind_failed;
    banner_title;
    banner_body(mode);
    mode_service;
    mode_headless;
    label_engine;
    label_listener;
    label_uptime;
    label_connections;
    label_traffic;
    label_last_error;
    label_profile;
    label_none;
    listener_running;
    listener_stopped;
    listener_degraded;
    listener_stub;
    btn_start;
    btn_stop;
    btn_restart;
    btn_reload;
    btn_shutdown;
    btn_close;
    section_engines;
    section_profiles;
    section_logs;
    section_hits;
    no_logs;
    no_profiles;
    hits_default(count);
    connecting;
    lost(code);
    done;
    failed_with(code);
    window_title;
}
