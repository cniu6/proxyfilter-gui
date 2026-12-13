//! Inline name validation for profile forms, mapped to fixed Chinese text.
use proxyfiter_core::{MAX_PROFILES, MAX_PROFILE_NAME_CHARS};

/// Why an inline name form cannot submit yet. `taken` holds the other
/// profiles' display names; comparison is case-insensitive like the library.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::ui) enum NameIssue {
    Empty,
    TooLong,
    /// Only checked when the form creates a new file.
    Limit,
    Duplicate,
}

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

/// User-facing text for a [`NameIssue`]; never contains paths or ids.
pub(in crate::ui) fn name_issue_text(issue: NameIssue) -> &'static str {
    match issue {
        NameIssue::Empty => "请输入档案名称",
        NameIssue::TooLong => "档案名称过长",
        NameIssue::Limit => "档案数量已达上限",
        NameIssue::Duplicate => "档案名称已存在",
    }
}

/// Default display name for a duplicate: 「<原名> 副本」, suffixing a
/// sequence number until it no longer collides (case-insensitive).
pub(in crate::ui) fn copy_default(name: &str, taken: &[String]) -> String {
    let base = format!("{name} 副本");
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
    fn name_issue_maps_every_failure_to_chinese() {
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
        for issue in [
            NameIssue::Empty,
            NameIssue::TooLong,
            NameIssue::Limit,
            NameIssue::Duplicate,
        ] {
            let text = name_issue_text(issue);
            assert!(!text.contains(['\\', '/']), "{text}");
        }
    }

    #[test]
    fn copy_default_avoids_existing_names() {
        let taken = vec!["档案 副本".to_owned(), "档案 副本 (2)".to_owned()];
        assert_eq!(copy_default("档案", &[]), "档案 副本");
        assert_eq!(copy_default("档案", &taken), "档案 副本 (3)");
        // Case-insensitive collision still advances the suffix.
        assert_eq!(
            copy_default("档案", &["档案 副本".to_uppercase()]),
            "档案 副本 (2)"
        );
    }
}
