//! Localized rendering helpers for library rows, summaries and action labels.
//! All text is rebuilt from catalog keys at render time so a language switch
//! never mutates a stored profile or a pending import.
#[cfg(test)]
use crate::i18n::profiles as tr;
#[cfg(test)]
use proxyfilter_core::RuleAction;

/// Neutral label for a routing action. The variant is decided structurally,
/// never by comparing display text, and proxy/interface ids are not rendered.
#[cfg(test)]
pub(crate) fn action_text(action: &RuleAction) -> &'static str {
    match action {
        RuleAction::Direct => crate::i18n::common::direct(),
        RuleAction::Block => crate::i18n::common::block(),
        RuleAction::Proxy(_) => tr::fixed_proxy(),
        RuleAction::DirectNic(_) => tr::fixed_nic(),
        RuleAction::AdaptiveGroup {
            fallback_direct: true,
            ..
        } => tr::adaptive_direct(),
        RuleAction::AdaptiveGroup { .. } => tr::adaptive_strict(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::{with_locale, Locale};

    #[test]
    fn action_labels_follow_the_language_without_leaking_ids() {
        let action = RuleAction::Proxy("private-node".into());
        with_locale(Locale::En, || {
            assert_eq!(action_text(&action), "Selected proxy")
        });
        with_locale(Locale::Zh, || assert_eq!(action_text(&action), "指定代理"));
        for locale in [Locale::En, Locale::Zh] {
            with_locale(locale, || {
                assert!(!action_text(&action).contains("private-node"));
                assert_eq!(
                    action_text(&RuleAction::AdaptiveGroup {
                        candidates: vec!["secret".into()],
                        fallback_direct: false,
                        max_latency_ms: 50,
                    }),
                    tr::adaptive_strict()
                );
            });
        }
    }
}
