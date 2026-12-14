//! Localized status text for profile operations. All reasons are stable
//! catalog keys: the UI never compares display text or error chains.
use crate::i18n::profiles as tr;

/// Reason a profile switch is refused while an editor or preview is open.
pub(crate) fn switch_blocker_text() -> &'static str {
    tr::switch_blocked()
}

/// Success banner after a switch, with an optional auto-backup name supplied
/// by the core. The name is user data rendered as an argument, never parsed.
pub(crate) fn switched_text(backup: Option<&str>) -> String {
    match backup {
        Some(name) => tr::switched_with_backup(name),
        None => tr::switched().to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::{with_locale, Locale};

    #[test]
    fn switch_notices_follow_the_language_and_keep_the_user_name() {
        for (locale, blocked, switched) in [
            (Locale::En, "Save or discard", "Profile switched."),
            (Locale::Zh, "请先保存或放弃", "已切换配置档案"),
        ] {
            with_locale(locale, || {
                assert!(switch_blocker_text().contains(blocked));
                assert_eq!(switched_text(None), switched);
                let with_backup = switched_text(Some("private-name"));
                assert!(with_backup.contains("private-name"));
                assert!(!with_backup.contains("switch_profile"));
            });
        }
    }
}
