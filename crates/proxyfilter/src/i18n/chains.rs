//! Proxy chains: list rows, the chain editor and rule action labels.
//! User-supplied names are display data, never translation keys.
crate::i18n::catalog! {
    namespace = "chains";
    filter_chains;
    add_chain;
    editor_title;
    editor_hint;
    name;
    notes;
    hops;
    hops_empty;
    available;
    entry;
    exit;
    target_site;
    reach_public;
    listening(address);
    front_only;
    layers_hint;
    probe_layers;
    all_added;
    save;
    saved;
    deleted;
    type_label(hops);
    badge(name);
    probe;
    delete_title;
    discard_title;
    length_error;
    hop_warning(name);
    group_warning(name);
    rows_empty;
    table_summary(groups, chains, nodes, online, total);
}
