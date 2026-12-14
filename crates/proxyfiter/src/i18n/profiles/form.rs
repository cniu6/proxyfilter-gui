//! Localized inline-form validation hints. Callers pass a stable variant,
//! never a raw error or user input; the catalog supplies both languages.
use crate::i18n::profiles as tr;

/// Stable reasons an inline name form cannot submit yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NameIssue {
    Empty,
    TooLong,
    /// Only checked when the form creates a new file.
    Limit,
    Duplicate,
}

/// Short, safe text for a [`NameIssue`]; never contains paths or ids.
pub(crate) fn issue_text(issue: NameIssue) -> &'static str {
    match issue {
        NameIssue::Empty => tr::name_empty(),
        NameIssue::TooLong => tr::name_too_long(),
        NameIssue::Limit => tr::name_limit(),
        NameIssue::Duplicate => tr::name_duplicate(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::{with_locale, Locale};

    #[test]
    fn every_issue_has_bilingual_text_without_paths() {
        for (locale, empty, long, limit, duplicate) in [
            (
                Locale::En,
                "Enter a profile name",
                "Profile name is too long",
                "Profile limit reached",
                "A profile with that name already exists",
            ),
            (
                Locale::Zh,
                "请输入档案名称",
                "档案名称过长",
                "档案数量已达上限",
                "档案名称已存在",
            ),
        ] {
            with_locale(locale, || {
                for (issue, expected) in [
                    (NameIssue::Empty, empty),
                    (NameIssue::TooLong, long),
                    (NameIssue::Limit, limit),
                    (NameIssue::Duplicate, duplicate),
                ] {
                    let text = issue_text(issue);
                    assert_eq!(text, expected);
                    assert!(!text.contains(['\\', '/']));
                }
            });
        }
    }
}
