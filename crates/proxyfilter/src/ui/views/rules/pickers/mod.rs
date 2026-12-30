//! Helpers shared by the program picker dialog and rule draft validation.

/// Literal basenames only: no separators, wildcards, control characters or
/// untrimmed edges, so a picked name round-trips through the `;` codec.
pub(super) fn usable_name(name: &str) -> bool {
    !name.is_empty()
        && name.trim() == name
        && !name.contains([';', '*', '?', '/', '\\', '\u{fffd}'])
        && !name.chars().any(char::is_control)
}
