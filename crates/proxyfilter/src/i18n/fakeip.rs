//! Built-in DNS and FakeIP settings. Keys live in their own catalog stem.
crate::i18n::catalog! {
    namespace = "fakeip";
    title;
    summary;
    enabled;
    enabled_detail;
    mode;
    mode_fake;
    mode_normal;
    pool;
    pool_placeholder;
    upstreams;
    upstreams_placeholder;
    listen_port;
    listen_port_placeholder;
    invalid_port;
    apply_hint;
    how_to;
    stats_title;
    stats_idle;
    stat_queries(count);
    stat_fake(count);
    stat_forwarded(count);
    stat_mappings(used, capacity);
    stat_closed(count);
    stat_errors(count);
}
