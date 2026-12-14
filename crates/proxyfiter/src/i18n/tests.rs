//! Checks are run by ordinary `cargo test`, including the headless job.
mod literals;

use super::{activate, current, with_locale, Language, Locale};

fn has_han(text: &str) -> bool {
    text.chars()
        .any(|c| matches!(c, '\u{3400}'..='\u{9fff}' | '\u{f900}'..='\u{faff}'))
}

/// Identifiers, units and brands that stay Latin in both catalogs.
fn known(word: &str) -> bool {
    matches!(
        word,
        "ProxyFiterGUI"
            | "ProxyFiter"
            | "proxyfiter"
            | "GPUI"
            | "Windows"
            | "Linux"
            | "macOS"
            | "Mixed"
            | "Clash"
            | "Mihomo"
            | "Proxifier"
            | "WinDivert"
            | "Winsock"
            | "Hook"
            | "DirectNIC"
            | "FakeIP"
            | "Fake"
            | "Shadowsocks"
            | "WinTun"
            | "Callout"
            | "DoH"
            | "DoT"
            | "IPv"
            | "ICMPv"
            | "MiB"
            | "KiB"
            | "GiB"
            | "ms"
            | "ns"
            | "min"
            | "localhost"
            | "example"
            | "org"
            | "com"
            | "exe"
            | "logs"
            | "toml"
            | "json"
            | "yaml"
            | "ppx"
            | "pac"
            | "no"
            | "resolve"
            | "enabled"
            | "true"
            | "false"
            | "manual"
            | "data"
            | "dir"
            | "headless"
            | "help"
            | "minimized"
            | "service"
            | "Mica"
            | "Alt"
            | "Acrylic"
            | "run"
            | "for"
            | "Ctrl"
            | "Cidr"
            | "PID"
            | "UDP"
            | "TCP"
            | "exports"
            | "proxy"
    )
}

/// Exact exceptions only: language endonyms are deliberately recognizable after
/// an accidental switch. A protocol-only label belongs in code, not the catalog.
pub(super) fn check_pair(module: &str, key: &str, en: &str, zh: &str) {
    let id = format!("{module}::{key}");
    assert!(
        !en.trim().is_empty() && !zh.trim().is_empty(),
        "empty translation: {id}"
    );
    if module.ends_with("::settings") && en == zh && matches!(en, "English" | "简体中文") {
        return;
    }
    assert!(!has_han(en), "Chinese in English: {id}: {en}");
    // Ignore interpolation fields, abbreviations, wire keywords, brands and units.
    let mut field = false;
    let visible: String = zh
        .chars()
        .filter(|ch| match ch {
            '{' => {
                field = true;
                false
            }
            '}' => {
                field = false;
                false
            }
            _ => !field,
        })
        .collect();
    // A placeholder-only template or an all-identifier pair is not prose.
    if !visible.chars().any(|c| c.is_ascii_alphabetic()) {
        return;
    }
    if en == zh {
        let words: Vec<_> = visible
            .split(|ch: char| !ch.is_ascii_alphabetic())
            .filter(|word| !word.is_empty())
            .collect();
        if words.iter().all(|word| known(word)) {
            return;
        }
    }
    assert!(has_han(zh), "untranslated Chinese: {id}: {zh}");
    // English fallbacks inside otherwise translated prose should not slip through.
    for word in visible.split(|ch: char| !ch.is_ascii_alphabetic()) {
        if word.len() <= 1 || word.chars().all(|c| c.is_ascii_uppercase()) {
            continue;
        }
        assert!(
            known(word),
            "review unexpected Latin text in {id}: {word} ({zh})"
        );
    }
}

#[test]
fn resolve_the_users_ui_language_not_a_country_code() {
    for tag in [
        "zh",
        "zh-CN",
        "zh-Hans",
        "zh-Hant-TW",
        "ZH_hk.UTF-8",
        " zh_SG@variant ",
    ] {
        assert_eq!(Locale::resolve(Language::System, Some(tag)), Locale::Zh);
        assert_eq!(Locale::resolve(Language::En, Some(tag)), Locale::En);
    }
    for tag in [
        None,
        Some(""),
        Some("C"),
        Some("en-GB"),
        Some("fr-CN"),
        Some("zhx"),
        Some("ja-JP"),
    ] {
        assert_eq!(Locale::resolve(Language::System, tag), Locale::En);
        assert_eq!(Locale::resolve(Language::Zh, tag), Locale::Zh);
    }
    assert_eq!(Locale::En.tag(), "en");
    assert_eq!(Locale::Zh.tag(), "zh-CN");
}

#[test]
fn live_switches_are_scoped_for_parallel_fixtures() {
    let previous = current();
    with_locale(Locale::En, || {
        assert_eq!(current(), Locale::En);
        assert_eq!(activate(Language::Zh), Locale::Zh);
        assert_eq!(current(), Locale::Zh);
        assert_eq!(activate(Language::En), Locale::En);
        let opaque = "自定义 name {reason} {n}";
        assert_eq!(super::problem::rule(8, opaque), format!("Rule 8: {opaque}"));
        with_locale(Locale::Zh, || {
            assert_eq!(
                super::problem::rule(8, opaque),
                format!("第 8 条规则：{opaque}")
            );
        });
        assert_eq!(current(), Locale::En);
    });
    assert_eq!(current(), previous);
}
