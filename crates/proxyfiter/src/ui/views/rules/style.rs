//! Presentation styles for the rules list. Each style lives in its own file
//! under `list/`; adding a style means adding one renderer plus one variant here.
use crate::i18n::rules::list as tr;

/// How the saved rules are laid out on the rules page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RuleStyle {
    /// Dense table: one line per rule, columns for priority, match, action, hits.
    #[default]
    Classic,
    /// Stacked cards: each rule is a panel with its conditions spelled out.
    Cards,
    /// Single-line rows: position, switch, name, summary, action, reorder.
    Compact,
    /// Evaluation flow: numbered nodes on a rail feeding condition cards.
    Flow,
}

impl RuleStyle {
    /// Stable key persisted in `ui_prefs.toml`.
    pub fn key(self) -> &'static str {
        match self {
            Self::Classic => "classic",
            Self::Cards => "cards",
            Self::Compact => "compact",
            Self::Flow => "flow",
        }
    }

    /// Parse a persisted key; unknown values fall back to the default.
    pub fn parse(key: &str) -> Self {
        match key {
            "cards" => Self::Cards,
            "compact" => Self::Compact,
            "flow" => Self::Flow,
            _ => Self::Classic,
        }
    }

    /// Localized label for buttons and menus.
    pub fn label(self) -> &'static str {
        match self {
            Self::Classic => tr::classic(),
            Self::Cards => tr::cards(),
            Self::Compact => tr::compact(),
            Self::Flow => tr::flow(),
        }
    }

    /// Every style in switcher order.
    pub const ALL: [Self; 4] = [Self::Classic, Self::Cards, Self::Compact, Self::Flow];
}

#[cfg(test)]
mod tests {
    use super::RuleStyle;

    #[test]
    fn keys_labels_and_parse_round_trip() {
        for style in RuleStyle::ALL {
            assert_eq!(RuleStyle::parse(style.key()), style);
            assert!(!style.label().is_empty());
        }
    }

    #[test]
    fn unknown_and_legacy_values_fall_back_to_classic() {
        for key in ["", "mosaic", "CLASSIC", "cards "] {
            assert_eq!(RuleStyle::parse(key), RuleStyle::Classic, "{key}");
        }
        assert_eq!(RuleStyle::parse("cards"), RuleStyle::Cards);
        assert_eq!(RuleStyle::parse("compact"), RuleStyle::Compact);
        assert_eq!(RuleStyle::parse("flow"), RuleStyle::Flow);
    }

    #[test]
    fn all_lists_every_variant_once() {
        let mut keys: Vec<&str> = RuleStyle::ALL.iter().map(|s| s.key()).collect();
        keys.sort_unstable();
        keys.dedup();
        assert_eq!(keys.len(), RuleStyle::ALL.len());
        assert_eq!(RuleStyle::ALL[0], RuleStyle::Classic);
    }
}
