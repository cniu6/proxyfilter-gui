//! The web console: its settings and sign-in page. No secret ever enters here.
crate::i18n::catalog! {
    namespace = "web";
    section;
    title;
    summary;
    ports;
    ports_summary;
    addresses;
    addresses_summary;
    adapters;
    adapters_summary;
    apply;
    token;
    token_summary;
    copy_link;
    open;
    new_token;
    listening(list);
    failed(list);
    missing(count);
    off;
    exposed;
    invalid_port(text);
    invalid_address(text);
    too_many;
    save_failed;
    #[cfg_attr(not(feature = "console"), allow(dead_code))]
    local_only;
    #[cfg_attr(not(feature = "console"), allow(dead_code))]
    service_restricted;
    #[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
    unreachable;
    invalid_settings;
    login_title;
    login_submit;
    login_wrong;
    login_wait;
    login_done;
    login_out;
    old_browser;
    #[cfg_attr(not(all(windows, feature = "web-shell")), allow(dead_code))]
    needs_browser;
    no_font;
    clipboard_blocked;
    entry;
    entry_summary;
    new_entry;
    password;
    password_summary;
    #[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
    current_password;
    new_password;
    set_password;
    password_is_set;
    no_password;
    password_saved;
    password_short;
    current_password_wrong;
    password_mismatch;
    password_prompt;
    password_again;
    invalid_entry;
    copy_address;
    login_no_password;
    window_pick_title;
    window_pick_detail;
}
