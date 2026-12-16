use crate::i18n::{common, shell as tr, with_locale, Locale};
use proxyfilter_core::RuleAction;

fn action_label(action: &RuleAction) -> &'static str {
    match action {
        RuleAction::Direct => common::direct(),
        RuleAction::Block => common::block(),
        RuleAction::DirectNic(_) => common::direct_nic(),
        RuleAction::Proxy(_) => tr::via_proxy(),
        RuleAction::AdaptiveGroup {
            fallback_direct: true,
            ..
        } => tr::adaptive_direct(),
        RuleAction::AdaptiveGroup { .. } => tr::adaptive_only(),
    }
}

#[test]
fn header_action_names_preserve_fallback_semantics_without_private_identifiers() {
    for (locale, direct, block, adapter, proxy, yes, no) in [
        (
            Locale::Zh,
            "直连",
            "阻断",
            "指定网卡直连",
            "指定代理",
            "可回退直连",
            "不回退直连",
        ),
        (
            Locale::En,
            "Direct",
            "Block",
            "Direct via interface",
            "Selected proxy",
            "can fall back to direct",
            "no direct fallback",
        ),
    ] {
        with_locale(locale, || {
            assert_eq!(action_label(&RuleAction::Direct), direct);
            assert_eq!(action_label(&RuleAction::Block), block);
            assert_eq!(
                action_label(&RuleAction::DirectNic("secret".into())),
                adapter
            );
            assert_eq!(action_label(&RuleAction::Proxy("secret".into())), proxy);
            for (fallback_direct, expected) in [(true, yes), (false, no)] {
                let action = RuleAction::AdaptiveGroup {
                    candidates: vec!["private".into()],
                    fallback_direct,
                    max_latency_ms: 500,
                };
                let label = action_label(&action);
                assert!(label.contains(expected) && !label.contains("private"));
            }
        });
    }
}
