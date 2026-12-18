//! Rule list styles: columns, cards, compact rows and flow tiles.
crate::i18n::catalog! {
    namespace = "rules.list";
    name;
    any;
    all;
    enabled;
    port;
    application;
    applications;
    host;
    target_host;
    action;
    protocol;
    hits;
    all_protocols;
    default;
    or;
    all_of;
    via(nic);
    count_times(count);
    rule_position(position, name);
    rule_state_summary(proto, state, hits);
    disabled;
    editing;
    first;
    last;
    select_rule;
    need_draft;
    clear_filter;
    no_matching_rules;
    default_rule_title;
    default_immutable;
    enabled_of_total(enabled, total);
    order_hint;
    col_enabled;
    edit_default;
}
