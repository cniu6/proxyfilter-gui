//! Inline name validation for profile forms. Reasons are catalog keys from
//! `i18n::profiles::form`; never compare or generate text from user input.
pub(in crate::ui) use crate::i18n::profiles::form::NameIssue;
use proxyfilter_core::{MAX_PROFILES, MAX_PROFILE_NAME_CHARS};

/// Validate a trimmed name against length, count and case-insensitive
/// duplicates. `taken` holds other profiles' display names; comparison is
/// case-insensitive like the library.
pub(in crate::ui) fn name_issue(
    name: &str,
    taken: &[String],
    total: usize,
    creating: bool,
) -> Option<NameIssue> {
    let name = name.trim();
    if name.is_empty() {
        return Some(NameIssue::Empty);
    }
    if name.chars().count() > MAX_PROFILE_NAME_CHARS {
        return Some(NameIssue::TooLong);
    }
    if creating && total >= MAX_PROFILES {
        return Some(NameIssue::Limit);
    }
    if taken.iter().any(|other| other.eq_ignore_ascii_case(name)) {
        return Some(NameIssue::Duplicate);
    }
    None
}

/// Default display name for a copy, suffixing a sequence number until it no
/// longer collides (case-insensitive). The suffix stays identical in both
/// languages; user names are never translated.
pub(in crate::ui) fn copy_default(name: &str, taken: &[String]) -> String {
    let base = format!("{name} copy");
    if !taken.iter().any(|n| n.eq_ignore_ascii_case(&base)) {
        return base;
    }
    for seq in 2..=MAX_PROFILES {
        let candidate = format!("{base} ({seq})");
        if !taken.iter().any(|n| n.eq_ignore_ascii_case(&candidate)) {
            return candidate;
        }
    }
    base
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn name_issue_covers_every_failure_without_inspecting_text() {
        let taken = vec!["家宽".to_owned(), "Work".to_owned()];
        assert_eq!(name_issue("", &taken, 0, true), Some(NameIssue::Empty));
        assert_eq!(name_issue("   ", &taken, 0, true), Some(NameIssue::Empty));
        let long = "名".repeat(MAX_PROFILE_NAME_CHARS + 1);
        assert_eq!(name_issue(&long, &taken, 0, true), Some(NameIssue::TooLong));
        assert_eq!(
            name_issue("家宽", &taken, 0, true),
            Some(NameIssue::Duplicate)
        );
        // Case-insensitive like the library's name_in_use.
        assert_eq!(
            name_issue("work", &taken, 0, true),
            Some(NameIssue::Duplicate)
        );
        assert_eq!(
            name_issue("新档案", &taken, MAX_PROFILES, true),
            Some(NameIssue::Limit)
        );
        // Rename never hits the create-only limit.
        assert_eq!(name_issue("新档案", &taken, MAX_PROFILES, false), None);
        assert_eq!(name_issue("新档案", &taken, 3, true), None);
    }

    #[test]
    fn copy_default_avoids_existing_names() {
        let taken = vec!["file copy".to_owned(), "file copy (2)".to_owned()];
        assert_eq!(copy_default("file", &[]), "file copy");
        assert_eq!(copy_default("file", &taken), "file copy (3)");
        // Case-insensitive collision still advances the suffix.
        assert_eq!(
            copy_default("file", &["FILE COPY".to_owned()]),
            "file copy (2)"
        );
    }
}
