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
            | "Google"
            | "Chrome"
            | "Edge"
            | "Minecraft"
            | "Xbox"
            | "Linux"
            | "Wayland"
            | "macOS"
            | "Mixed"
            | "Clash"
            | "Mihomo"
            | "Xray"
            | "IPsec"
            | "FlClash"
            | "rayN"
            | "sing"
            | "box"
            | "svchost"
            | "Proxifier"
            | "WinDivert"
            | "WinpkFilter"
            | "proxychains"
            | "ntkernel"
            | "Packet"
            | "Filter"
            | "Winsock"
            | "Hook"
            | "DirectNIC"
            | "FakeIP"
            | "Esc"
            | "Fake"
            | "Shadowsocks"
            | "Cloudflare"
            | "Quad"
            | "DNSPod"
            | "SS"
            | "WinTun"
            | "Callout"
            | "DoH"
            // The parts of a DoH address, shown as an example to type.
            | "https"
            | "dns"
            | "query"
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
            | "baidu"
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
            | "CMD"
            | "exports"
            | "proxy"
            | "Shift"
            | "WS"
            | "GitHub"
            | "Rust"
            | "Go"
            | "setuid"
            | "ping"
            | "Apache"
            | "License"
            | "WinINet"
            | "smoltcp"
            | "GeoSite"
            | "GeoIP"
            | "geosite"
            | "geoip"
            | "cn"
            | "fly"
            | "http"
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
            | "gh"
            | "ghproxy"
            | "gitclone"
            | "NetworkManager"
            | "Polkit"
            | "Agent"
            | "autostart"
            | "config"
            | "connections"
            | "encryption"
            | "engine"
            | "hits"
            | "list"
            | "ports"
            | "profiles"
            | "prompt"
            | "proxies"
            | "rules"
            | "tools"
            | "validate"
            | "web"
            | "wifi"
            | "LaunchDaemon"
            | "LocalSystem"
            | "PowerShell"
            | "bash"
            | "launchd"
            | "sh"
            | "systemd"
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
    for locale in Locale::ALL {
        // Ask the pack itself: `lookup_in` would hide a gap behind English.
        let value = super::embedded_catalog(locale)
            .get(full_key)
            .copied()
            .unwrap_or_else(|| panic!("missing {locale:?} entry for {full_key}"));
        assert!(
            !value.trim().is_empty(),
            "empty translation {locale:?}::{full_key}"
        );
        check_placeholders(full_key, locale, value, args);
        let chinese_or_japanese = matches!(locale, Locale::Zh | Locale::ZhTw | Locale::Ja);
        // The language names are written in their own script everywhere.
        let own_name = full_key.starts_with("settings.")
            && matches!(value, "简体中文" | "繁體中文" | "日本語");
        assert!(
            chinese_or_japanese || own_name || !has_han(value),
            "Han character in {locale:?}::{full_key}: {value}"
        );
    }

    if full_key.starts_with("settings.")
        && en == zh
        && matches!(
            en,
            "English"
                | "简体中文"
                | "繁體中文"
                | "日本語"
                | "Español"
                | "Deutsch"
                | "한국어"
                | "Français"
                | "Русский"
                | "Türkçe"
                | "Português (Brasil)"
                | "עברית"
                | "Українська"
                | "العربية"
        )
    {
        return;
    }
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
fn tun_modal_describes_current_mtu_system_stack_and_preset_numbers() {
    use proxyfilter_core::{AppConfig, TunStackProfile};

    let default_mtu = AppConfig::default().tun_mtu;
    let (a_ring, a_min, a_max, a_idle) = TunStackProfile::Adaptive.preset_values().unwrap();
    let (h_ring, h_min, h_max, h_idle) = TunStackProfile::HighThroughput.preset_values().unwrap();

    fn numbers(text: &str) -> Vec<u32> {
        text.split(|c: char| !c.is_ascii_digit())
            .filter(|s| !s.is_empty())
            .map(|s| s.parse().unwrap())
            .collect()
    }

    for locale in Locale::ALL {
        let mtu_hint = lookup_in(locale, "tun_modal.mtu_hint");
        assert!(
            mtu_hint.contains(&default_mtu.to_string()),
            "mtu_hint in {locale:?} should mention default MTU {default_mtu}: {mtu_hint}"
        );
        let note = lookup_in(locale, "tun_modal.stack_honest_note");
        assert!(note.contains("smoltcp") && note.contains("Windows"));

        let adaptive = numbers(lookup_in(locale, "tun_modal.profile_desc_adaptive"));
        assert!(
            adaptive.starts_with(&[u32::from(a_ring), u32::from(a_min), u32::from(a_max)]),
            "adaptive preset numbers in {locale:?}: {adaptive:?}"
        );
        assert_eq!(
            adaptive[3],
            a_idle / 1000,
            "adaptive idle seconds in {locale:?}"
        );

        let high = numbers(lookup_in(locale, "tun_modal.profile_desc_high_throughput"));
        assert!(
            high.starts_with(&[u32::from(h_ring), u32::from(h_min), u32::from(h_max)]),
            "high throughput preset numbers in {locale:?}: {high:?}"
        );
        assert_eq!(
            high[3],
            h_idle / 1000,
            "high throughput idle seconds in {locale:?}"
        );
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
        Some("nl-NL"),
        Some("zhx"),
    ] {
        assert_eq!(Locale::resolve(Language::System, tag), Locale::En);
        assert_eq!(Locale::resolve(Language::Zh, tag), Locale::Zh);
        assert_eq!(Locale::resolve(Language::ZhTw, tag), Locale::ZhTw);
        assert_eq!(Locale::resolve(Language::Ja, tag), Locale::Ja);
    }
    for (tag, locale) in [
        ("es-MX", Locale::Es),
        ("de_AT.UTF-8", Locale::De),
        ("ko-KR", Locale::Ko),
        ("fr-CN", Locale::Fr),
        ("ru_RU", Locale::Ru),
        ("tr-TR", Locale::Tr),
        ("pt-PT", Locale::PtBr),
        ("he-IL", Locale::He),
        ("iw_IL", Locale::He),
        ("uk-UA", Locale::Uk),
        ("ar-EG", Locale::Ar),
    ] {
        assert_eq!(Locale::resolve(Language::System, Some(tag)), locale);
        assert_eq!(Locale::resolve(Language::En, Some(tag)), Locale::En);
    }
    assert_eq!(Locale::En.tag(), "en");
    assert_eq!(Locale::Zh.tag(), "zh-CN");
    assert_eq!(Locale::ZhTw.tag(), "zh-TW");
    assert_eq!(Locale::Ja.tag(), "ja-JP");
}

#[test]
fn every_pack_is_saved_under_the_tag_that_names_it() {
    for (index, locale) in Locale::ALL.into_iter().enumerate() {
        assert_eq!(locale as usize, index);
        let saved = format!("language = \"{}\"", locale.tag());
        let table: std::collections::HashMap<String, Language> = toml::from_str(&saved).unwrap();
        assert_eq!(Locale::resolve(table["language"], None), locale);
    }
}

#[test]
fn right_to_left_lines_are_embedded_and_stored_names_are_not() {
    let title = lookup_in(Locale::He, "shell.tray_exit");
    assert!(
        title.starts_with('\u{202b}') && title.ends_with('\u{202c}'),
        "{title:?}"
    );
    assert_eq!(
        super::right_to_left("TCP\nمنفذ TCP."),
        "TCP\n\u{202b}منفذ TCP.\u{202c}"
    );
    let size: &[(&str, &dyn std::fmt::Display)] = &[("n", &"0 B")];
    assert_eq!(super::fill("Total {n}", size), "Total 0 B");
    assert_eq!(
        super::fill("\u{202b}סה״כ {n}\u{202c}", size),
        "\u{202b}סה״כ \u{2068}0 B\u{2069}\u{202c}"
    );
    for locale in Locale::ALL {
        for key in super::STORED_AS_DATA {
            let value = lookup_in(locale, key);
            assert_ne!(value, key);
            assert!(
                !value.contains(['\u{202b}', '\u{202c}']),
                "{locale:?}::{key}"
            );
        }
    }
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
