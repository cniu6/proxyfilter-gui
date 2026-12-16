//! On-demand pickers shared by the list page and the rule editor. Every
//! panel is user-triggered, generation-guarded and cleared on navigation.
pub(in crate::ui) mod conn_actions;
pub(in crate::ui) mod conn_bar;
pub(in crate::ui) mod conn_data;
pub(in crate::ui) mod conn_rows;
pub(in crate::ui) mod conn_view;
pub(in crate::ui) mod connections;

/// Literal basenames only: no separators, wildcards, control characters or
/// untrimmed edges, so a picked name round-trips through the `;` codec.
pub(super) fn usable_name(name: &str) -> bool {
    !name.is_empty()
        && name.trim() == name
        && !name.contains([';', '*', '?', '/', '\\', '\u{fffd}'])
        && !name.chars().any(char::is_control)
}
