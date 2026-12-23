//! Checks are run by ordinary `cargo test`, including the headless job.
mod literals;

use super::{activate, current, lookup_in, render, with_locale, Language, Locale};

fn has_han(text: &str) -> bool {
    text.chars()
        .any(|c| matches!(c, '\u{3400}'..='\u{9fff}' | '\u{f900}'..='\u{faff}'))
}

/// Identifiers, units and brands that stay Latin in non-Latin catalogs.
fn known(word: &str) -> bool {
    matches!(
        word,
        "ProxyFilterGUI"
            | "ProxyFilter"
            | "proxyfilter"
            | "GPUI"
            | "Windows"
            | "Linux"
            | "Wayland"
            | "macOS"
            | "Mixed"
            | "Clash"
            | "Mihomo"
            | "Xray"
            | "FlClash"
            | "rayN"
            | "sing"
            | "box"
            | "svchost"
            | "Proxifier"
            | "WinDivert"
            | "Winsock"
            | "Hook"
            | "DirectNIC"
            | "FakeIP"
            | "Esc"
            | "Fake"
            | "Shadowsocks"
            | "SS"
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
            | "locales"
            | "tag"
            | "toml"
            | "json"
            | "yaml"
            | "ppx"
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
            | "version"
            | "minimized"
            | "service"
            | "ipc"
            | "status"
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
            | "Shift"
            | "WS"
            | "GitHub"
            | "Rust"
            | "Apache"
            | "License"
            | "WinINet"
            | "smoltcp"
            | "wintun"
            | "dll"
            | "sys"
            | "Secure"
            | "Boot"
            | "ProxyBridge"
            | "drivers"
            | "root"
            | "dev"
            | "net"
            | "tun"
            | "utun"
            | "iproute"
            | "ip"
            | "cgroup"
            | "nftables"
            | "cproxy"
            | "auto"
            | "redirect"
            | "eBPF"
            | "Network"
            | "Extension"
            | "Mac"
            | "Wi"
            | "Fi"
            | "WLANSvc"
            | "pf"
            | "nft"
            | "Base"
            | "Mbps"
    )
}

fn check_placeholders(full_key: &str, locale: Locale, text: &str, args: &[&str]) {
    for &arg in args {
        let token = format!("{{{arg}}}");
        assert!(
            text.contains(&token),
            "missing placeholder {token} in {locale:?} for {full_key}: {text}"
        );
    }
}

pub(super) fn check_json_key(full_key: &'static str, args: &[&str]) {
    let en = lookup_in(Locale::En, full_key);
    let zh = lookup_in(Locale::Zh, full_key);
    let tw = lookup_in(Locale::ZhTw, full_key);
    let ja = lookup_in(Locale::Ja, full_key);
    assert_ne!(en, full_key, "missing English entry for {full_key}");
    assert_ne!(zh, full_key, "missing zh-CN entry for {full_key}");
    assert_ne!(tw, full_key, "missing zh-TW entry for {full_key}");
    assert_ne!(ja, full_key, "missing ja-JP entry for {full_key}");

    for (locale, value) in [
        (Locale::En, en),
        (Locale::Zh, zh),
        (Locale::ZhTw, tw),
        (Locale::Ja, ja),
    ] {
        assert!(
            !value.trim().is_empty(),
            "empty translation {locale:?}::{full_key}"
        );
        check_placeholders(full_key, locale, value, args);
    }

    if full_key.starts_with("settings.")
        && en == zh
        && matches!(en, "English" | "简体中文" | "繁體中文" | "日本語")
    {
        return;
    }
    assert!(!has_han(en), "Han character in English: {full_key}: {en}");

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
    if visible.chars().any(|c| c.is_ascii_alphabetic()) {
        if en == zh {
            let words: Vec<_> = visible
                .split(|ch: char| !ch.is_ascii_alphabetic())
                .filter(|word| !word.is_empty())
                .collect();
            if words.iter().all(|word| known(word)) {
                return;
            }
        }
        assert!(has_han(zh), "untranslated zh-CN: {full_key}: {zh}");
        for word in visible.split(|ch: char| !ch.is_ascii_alphabetic()) {
            if word.len() <= 1 || word.chars().all(|c| c.is_ascii_uppercase()) {
                continue;
            }
            assert!(
                known(word),
                "unexpected Latin text in {full_key}: {word} ({zh})"
            );
        }
    }
}

#[test]
fn about_names_the_workspace_license_separately_from_bundled_components() {
    for locale in Locale::ALL {
        let summary = lookup_in(locale, "settings.about_license_summary");
        assert!(summary.contains(env!("CARGO_PKG_LICENSE")));
        assert!(!summary.contains("Apache-2.0"));
    }
}

#[test]
fn resolve_the_users_ui_language_not_a_country_code() {
    for tag in ["zh", "zh-CN", "zh-Hans", "zh_CHS", " zh_SG@variant "] {
        assert_eq!(Locale::resolve(Language::System, Some(tag)), Locale::Zh);
        assert_eq!(Locale::resolve(Language::En, Some(tag)), Locale::En);
    }
    for tag in ["zh-TW", "zh-Hant-TW", "ZH_hk.UTF-8", "zh-MO", "zh-CHT"] {
        assert_eq!(Locale::resolve(Language::System, Some(tag)), Locale::ZhTw);
    }
    for tag in ["ja", "ja-JP", "ja_JP.UTF-8"] {
        assert_eq!(Locale::resolve(Language::System, Some(tag)), Locale::Ja);
    }
    for tag in [
        None,
        Some(""),
        Some("C"),
        Some("en-GB"),
        Some("fr-CN"),
        Some("zhx"),
    ] {
        assert_eq!(Locale::resolve(Language::System, tag), Locale::En);
        assert_eq!(Locale::resolve(Language::Zh, tag), Locale::Zh);
        assert_eq!(Locale::resolve(Language::ZhTw, tag), Locale::ZhTw);
        assert_eq!(Locale::resolve(Language::Ja, tag), Locale::Ja);
    }
    assert_eq!(Locale::En.tag(), "en");
    assert_eq!(Locale::Zh.tag(), "zh-CN");
    assert_eq!(Locale::ZhTw.tag(), "zh-TW");
    assert_eq!(Locale::Ja.tag(), "ja-JP");
}

#[test]
fn live_switches_are_scoped_for_parallel_fixtures() {
    let previous = current();
    with_locale(Locale::En, || {
        assert_eq!(current(), Locale::En);
        assert_eq!(activate(Language::Zh), Locale::Zh);
        assert_eq!(current(), Locale::Zh);
        assert_eq!(activate(Language::ZhTw), Locale::ZhTw);
        assert_eq!(current(), Locale::ZhTw);
        assert_eq!(activate(Language::Ja), Locale::Ja);
        assert_eq!(current(), Locale::Ja);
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

#[test]
fn render_replaces_named_placeholders_and_keeps_unmatched_braces_safe() {
    let n = 42;
    assert_eq!(
        render("Rule {n}: {label}", &[("n", &n), ("label", &"ok")]),
        "Rule 42: ok"
    );
    assert_eq!(render("{missing {n}", &[("n", &7)]), "{missing 7");
    assert_eq!(render("plain text", &[]), "plain text");
}

#[test]
fn external_json_packs_discover_valid_packs_and_reject_oversize_or_bad_tags() {
    let dir = tempfile::tempdir().unwrap();
    let locales = dir.path().join("locales");
    std::fs::create_dir_all(locales.join("ko-KR")).unwrap();
    std::fs::write(
        locales.join("ko-KR").join("shell.json"),
        r#"{"overview": "트래픽 개요"}"#,
    )
    .unwrap();
    std::fs::write(
        locales.join("ko-KR").join("_meta.json"),
        r#"{"name": "한국어"}"#,
    )
    .unwrap();
    std::fs::write(
        locales.join("de-DE.json"),
        r#"{"_meta": {"name": "Deutsch"}, "shell": {"overview": "Übersicht"}}"#,
    )
    .unwrap();
    std::fs::write(
        locales.join("fr-FR.json"),
        r#"{"meta": {"name": "Français"}, "shell": {"overview": "Aperçu"}}"#,
    )
    .unwrap();
    std::fs::write(
        locales.join("bad..tag.json"),
        r#"{"shell":{"overview":"x"}}"#,
    )
    .unwrap();
    std::fs::write(locales.join("oversized.json"), vec![b' '; 300 * 1024]).unwrap();

    let parsed = super::external::parse_pack_dir_for_test(dir.path());
    assert!(parsed.contains_key("ko-KR"));
    assert!(parsed.contains_key("de-DE"));
    assert!(parsed.contains_key("fr-FR"));
    assert!(!parsed.contains_key("bad..tag"));
    assert!(!parsed.contains_key("oversized"));
    assert_eq!(parsed["ko-KR"].0, "한국어");
    assert_eq!(parsed["de-DE"].0, "Deutsch");
    assert_eq!(parsed["fr-FR"].0, "Français");
    assert!(parsed["ko-KR"].1.contains(&"shell.overview".to_owned()));
    assert!(parsed["de-DE"].1.contains(&"shell.overview".to_owned()));
    assert!(parsed["fr-FR"].1.contains(&"shell.overview".to_owned()));
}
