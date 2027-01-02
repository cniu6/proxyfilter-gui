//! The app owns one display language, shared by the CLI, all windows and workers.
//! Translations live in `crates/proxyfilter/locales/<tag>/*.json` plus optional
//! external JSON packs on disk, with `en` guaranteed as final fallback.
mod external;

use proxyfilter_core::Language;
use std::collections::HashMap;
use std::fmt::Display;
use std::path::Path;
#[cfg(not(test))]
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::OnceLock;

#[cfg(feature = "console")]
#[cfg(feature = "desktop")]
pub(crate) use external::{custom_packs, reload as reload_external};

/// Built-in embedded language pack selection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum Locale {
    En = 0,
    Zh = 1,
    ZhTw = 2,
    Ja = 3,
    Es = 4,
    De = 5,
    Ko = 6,
    Fr = 7,
    Ru = 8,
    Tr = 9,
    PtBr = 10,
    He = 11,
    Uk = 12,
    Ar = 13,
}

impl Locale {
    /// Every built-in pack, indexed by its discriminant.
    pub(crate) const ALL: [Self; 14] = [
        Self::En,
        Self::Zh,
        Self::ZhTw,
        Self::Ja,
        Self::Es,
        Self::De,
        Self::Ko,
        Self::Fr,
        Self::Ru,
        Self::Tr,
        Self::PtBr,
        Self::He,
        Self::Uk,
        Self::Ar,
    ];

    /// Hebrew and Arabic are read right to left.
    pub(crate) fn is_rtl(self) -> bool {
        matches!(self, Self::He | Self::Ar)
    }

    pub(crate) fn from_tag(tag: &str) -> Option<Self> {
        let mut parts = tag.trim().split(['-', '_', '.', '@']);
        let language = parts.next()?.trim();
        // One pack per language; `pt-PT` reads the Brazilian one and `iw` is
        // the retired code for Hebrew that some systems still report.
        for (code, locale) in [
            ("en", Self::En),
            ("ja", Self::Ja),
            ("es", Self::Es),
            ("de", Self::De),
            ("ko", Self::Ko),
            ("fr", Self::Fr),
            ("ru", Self::Ru),
            ("tr", Self::Tr),
            ("pt", Self::PtBr),
            ("he", Self::He),
            ("iw", Self::He),
            ("uk", Self::Uk),
            ("ar", Self::Ar),
        ] {
            if language.eq_ignore_ascii_case(code) {
                return Some(locale);
            }
        }
        if language.eq_ignore_ascii_case("zh") {
            let subtags: Vec<_> = parts.take_while(|p| p.len() > 1).collect();
            for part in &subtags {
                if part.eq_ignore_ascii_case("Hant") || part.eq_ignore_ascii_case("CHT") {
                    return Some(Self::ZhTw);
                }
                if part.eq_ignore_ascii_case("Hans") || part.eq_ignore_ascii_case("CHS") {
                    return Some(Self::Zh);
                }
            }
            if subtags.iter().any(|part| {
                part.eq_ignore_ascii_case("TW")
                    || part.eq_ignore_ascii_case("HK")
                    || part.eq_ignore_ascii_case("MO")
            }) {
                return Some(Self::ZhTw);
            }
            return Some(Self::Zh);
        }
        None
    }

    fn resolve(preference: Language, system: Option<&str>) -> Self {
        match preference {
            Language::En => Self::En,
            Language::Zh => Self::Zh,
            Language::ZhTw => Self::ZhTw,
            Language::Ja => Self::Ja,
            Language::Es => Self::Es,
            Language::De => Self::De,
            Language::Ko => Self::Ko,
            Language::Fr => Self::Fr,
            Language::Ru => Self::Ru,
            Language::Tr => Self::Tr,
            Language::PtBr => Self::PtBr,
            Language::He => Self::He,
            Language::Uk => Self::Uk,
            Language::Ar => Self::Ar,
            Language::System => system.and_then(Self::from_tag).unwrap_or(Self::En),
        }
    }

    pub(crate) fn tag(self) -> &'static str {
        match self {
            Self::En => "en",
            Self::Zh => "zh-CN",
            Self::ZhTw => "zh-TW",
            Self::Ja => "ja-JP",
            Self::Es => "es",
            Self::De => "de",
            Self::Ko => "ko",
            Self::Fr => "fr",
            Self::Ru => "ru",
            Self::Tr => "tr",
            Self::PtBr => "pt-BR",
            Self::He => "he",
            Self::Uk => "uk",
            Self::Ar => "ar",
        }
    }
}

#[cfg(not(test))]
static ACTIVE_LOCALE: AtomicU8 = AtomicU8::new(Locale::En as u8);

#[cfg(all(feature = "console", not(test)))]
thread_local! {
    static OVERRIDE_LOCALE: std::cell::Cell<Option<Locale>> = const { std::cell::Cell::new(None) };
}

#[cfg(test)]
thread_local! {
    // Keep existing Chinese regression fixtures independent of the test host and
    // of concurrent English fixtures. Tests must not set the process UI locale.
    static TEST_LOCALE: std::cell::Cell<Locale> = const { std::cell::Cell::new(Locale::Zh) };
}

pub(crate) fn current() -> Locale {
    #[cfg(test)]
    return TEST_LOCALE.get();
    #[cfg(not(test))]
    {
        #[cfg(feature = "console")]
        if let Some(locale) = OVERRIDE_LOCALE.get() {
            return locale;
        }
        Locale::ALL
            .get(usize::from(ACTIVE_LOCALE.load(Ordering::Relaxed)))
            .copied()
            .unwrap_or(Locale::En)
    }
}

/// The language of the computer the program runs on.
#[cfg(not(target_arch = "wasm32"))]
fn system_locale() -> Option<String> {
    sys_locale::get_locale()
}

/// The web page follows the computer that serves it, not the browser.
#[cfg(target_arch = "wasm32")]
fn system_locale() -> Option<String> {
    crate::core::host().locale
}

/// Called at startup and on the GPUI thread only after the preference was saved.
pub(crate) fn activate(preference: Language) -> Locale {
    external::clear_custom();
    let system = if preference == Language::System {
        system_locale()
    } else {
        None
    };
    let locale = Locale::resolve(preference, system.as_deref());
    #[cfg(not(test))]
    ACTIVE_LOCALE.store(locale as u8, Ordering::Relaxed);
    #[cfg(test)]
    TEST_LOCALE.set(locale);
    #[cfg(all(feature = "desktop", not(test)))]
    gpui_kit::component::set_locale(locale.tag());
    locale
}

/// Activate an external runtime JSON pack (falls back key-by-key to `en`).
#[cfg_attr(not(feature = "console"), allow(dead_code))]
pub(crate) fn activate_custom(tag: &str, data_dir: Option<&Path>) -> bool {
    external::reload(data_dir);
    let ok = external::activate_custom(tag);
    if ok {
        #[cfg(all(feature = "desktop", not(test)))]
        gpui_kit::component::set_locale("en");
    }
    ok
}

/// Run `f` with a thread-local built-in locale override without mutating the
/// process display language. Used by bilingual startup recovery screens and tests.
#[cfg(any(feature = "console", test))]
pub(crate) fn with_locale<T>(locale: Locale, f: impl FnOnce() -> T) -> T {
    #[cfg(test)]
    {
        struct Restore(Locale);
        impl Drop for Restore {
            fn drop(&mut self) {
                TEST_LOCALE.set(self.0);
            }
        }
        let _guard = Restore(TEST_LOCALE.replace(locale));
        f()
    }
    #[cfg(not(test))]
    {
        struct Restore(Option<Locale>);
        impl Drop for Restore {
            fn drop(&mut self) {
                OVERRIDE_LOCALE.set(self.0);
            }
        }
        let _guard = Restore(OVERRIDE_LOCALE.replace(Some(locale)));
        f()
    }
}

macro_rules! embed_locale_sections {
    ($dir:literal) => {{
        &[
            (
                "cli",
                include_str!(concat!("../../locales/", $dir, "/cli.json")),
            ),
            (
                "encryption",
                include_str!(concat!("../../locales/", $dir, "/encryption.json")),
            ),
            (
                "problem",
                include_str!(concat!("../../locales/", $dir, "/problem.json")),
            ),
            (
                "runtime",
                include_str!(concat!("../../locales/", $dir, "/runtime.json")),
            ),
            (
                "ipc",
                include_str!(concat!("../../locales/", $dir, "/ipc.json")),
            ),
            (
                "web",
                include_str!(concat!("../../locales/", $dir, "/web.json")),
            ),
            #[cfg(any(feature = "console", test))]
            (
                "batch_io",
                include_str!(concat!("../../locales/", $dir, "/batch_io.json")),
            ),
            #[cfg(any(feature = "console", test))]
            (
                "chains",
                include_str!(concat!("../../locales/", $dir, "/chains.json")),
            ),
            #[cfg(any(feature = "console", test))]
            (
                "common",
                include_str!(concat!("../../locales/", $dir, "/common.json")),
            ),
            #[cfg(any(feature = "console", test))]
            (
                "connections",
                include_str!(concat!("../../locales/", $dir, "/connections.json")),
            ),
            #[cfg(any(feature = "console", test))]
            (
                "engines",
                include_str!(concat!("../../locales/", $dir, "/engines.json")),
            ),
            #[cfg(any(feature = "console", test))]
            (
                "nodes",
                include_str!(concat!("../../locales/", $dir, "/nodes.json")),
            ),
            #[cfg(any(feature = "console", test))]
            (
                "upstream_auth",
                include_str!(concat!("../../locales/", $dir, "/upstream_auth.json")),
            ),
            #[cfg(any(feature = "console", test))]
            (
                "overview",
                include_str!(concat!("../../locales/", $dir, "/overview.json")),
            ),
            #[cfg(any(feature = "console", test))]
            (
                "profiles",
                include_str!(concat!("../../locales/", $dir, "/profiles.json")),
            ),
            #[cfg(any(feature = "console", test))]
            (
                "protection",
                include_str!(concat!("../../locales/", $dir, "/protection.json")),
            ),
            #[cfg(any(feature = "console", test))]
            (
                "rule_editor",
                include_str!(concat!("../../locales/", $dir, "/rule_editor.json")),
            ),
            #[cfg(any(feature = "console", test))]
            (
                "rules",
                include_str!(concat!("../../locales/", $dir, "/rules.json")),
            ),
            #[cfg(any(feature = "console", test))]
            (
                "rules.actions",
                include_str!(concat!("../../locales/", $dir, "/rules.actions.json")),
            ),
            #[cfg(any(feature = "console", test))]
            (
                "rules.bar",
                include_str!(concat!("../../locales/", $dir, "/rules.bar.json")),
            ),
            #[cfg(any(feature = "console", test))]
            (
                "rules.editor",
                include_str!(concat!("../../locales/", $dir, "/rules.editor.json")),
            ),
            #[cfg(any(feature = "console", test))]
            (
                "rules.list",
                include_str!(concat!("../../locales/", $dir, "/rules.list.json")),
            ),
            #[cfg(any(feature = "console", test))]
            (
                "rules.pickers",
                include_str!(concat!("../../locales/", $dir, "/rules.pickers.json")),
            ),
            #[cfg(any(feature = "console", test))]
            (
                "rules.programs",
                include_str!(concat!("../../locales/", $dir, "/rules.programs.json")),
            ),
            #[cfg(any(feature = "console", test))]
            (
                "rules.templates",
                include_str!(concat!("../../locales/", $dir, "/rules.templates.json")),
            ),
            #[cfg(any(feature = "console", test))]
            (
                "tun_modal",
                include_str!(concat!("../../locales/", $dir, "/tun_modal.json")),
            ),
            #[cfg(any(feature = "console", test))]
            (
                "wifi",
                include_str!(concat!("../../locales/", $dir, "/wifi.json")),
            ),
            #[cfg(any(feature = "console", test))]
            (
                "desk",
                include_str!(concat!("../../locales/", $dir, "/desk.json")),
            ),
            #[cfg(any(feature = "console", test))]
            (
                "tools",
                include_str!(concat!("../../locales/", $dir, "/tools.json")),
            ),
            #[cfg(any(feature = "console", test))]
            (
                "ip_info",
                include_str!(concat!("../../locales/", $dir, "/ip_info.json")),
            ),
            #[cfg(any(feature = "console", test))]
            (
                "port_lookup",
                include_str!(concat!("../../locales/", $dir, "/port_lookup.json")),
            ),
            #[cfg(any(feature = "console", test))]
            (
                "ports",
                include_str!(concat!("../../locales/", $dir, "/ports.json")),
            ),
            #[cfg(any(feature = "console", test))]
            (
                "settings",
                include_str!(concat!("../../locales/", $dir, "/settings.json")),
            ),
            #[cfg(any(feature = "console", test))]
            (
                "shell",
                include_str!(concat!("../../locales/", $dir, "/shell.json")),
            ),
            #[cfg(any(feature = "console", test))]
            (
                "startup_scripts",
                include_str!(concat!("../../locales/", $dir, "/startup_scripts.json")),
            ),
            #[cfg(any(feature = "console", test))]
            (
                "update",
                include_str!(concat!("../../locales/", $dir, "/update.json")),
            ),
            #[cfg(any(feature = "console", test))]
            (
                "rule_data",
                include_str!(concat!("../../locales/", $dir, "/rule_data.json")),
            ),
            #[cfg(any(feature = "console", test))]
            (
                "fakeip",
                include_str!(concat!("../../locales/", $dir, "/fakeip.json")),
            ),
            #[cfg(any(feature = "console", test))]
            (
                "logs",
                include_str!(concat!("../../locales/", $dir, "/logs.json")),
            ),
        ]
    }};
}

/// Entries that become the user's own data (the name of a new rule), so they
/// must not carry invisible direction marks into the configuration file.
const STORED_AS_DATA: [&str; 6] = [
    "rule_editor.draft_name_seed",
    "rules.clone_suffix",
    "rules.templates.anti_loop_direct",
    "rules.templates.local_lan_direct",
    "rules.templates.block_quic_hint",
    "rules.templates.dns_direct_hint",
];

/// Wrap each right-to-left line in an embedding (RLE … PDF). Text layout starts
/// left to right on Windows, and elsewhere takes its direction from the first
/// letter, which is often a Latin protocol name; both misplace punctuation.
fn right_to_left(text: &str) -> String {
    let rtl = |c: char| matches!(c, '\u{0590}'..='\u{08ff}' | '\u{fb1d}'..='\u{fdff}' | '\u{fe70}'..='\u{fefc}');
    text.split('\n')
        .map(|line| {
            if line.chars().any(rtl) {
                format!("\u{202b}{line}\u{202c}")
            } else {
                line.to_owned()
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn parse_embedded_sections(
    locale: Locale,
    sections: &[(&str, &str)],
) -> HashMap<String, &'static str> {
    let mut out = HashMap::new();
    for &(ns, raw) in sections {
        let Ok(serde_json::Value::Object(map)) = serde_json::from_str(raw) else {
            continue;
        };
        for (k, v) in map {
            if let serde_json::Value::String(text) = v {
                if !text.trim().is_empty() {
                    let key = format!("{ns}.{k}");
                    // The command line writes to consoles that do not lay
                    // out right-to-left text at all.
                    let text = if locale.is_rtl()
                        && ns != "cli"
                        && !STORED_AS_DATA.contains(&key.as_str())
                    {
                        right_to_left(&text)
                    } else {
                        text
                    };
                    let leaked: &'static str = Box::leak(text.into_boxed_str());
                    out.insert(key, leaked);
                }
            }
        }
    }
    out
}

fn embedded_catalog(locale: Locale) -> &'static HashMap<String, &'static str> {
    static CACHE: [OnceLock<HashMap<String, &'static str>>; Locale::ALL.len()] =
        [const { OnceLock::new() }; Locale::ALL.len()];
    CACHE[locale as usize].get_or_init(|| {
        let sections: &[(&str, &str)] = match locale {
            Locale::En => embed_locale_sections!("en"),
            Locale::Zh => embed_locale_sections!("zh-CN"),
            Locale::ZhTw => embed_locale_sections!("zh-TW"),
            Locale::Ja => embed_locale_sections!("ja-JP"),
            Locale::Es => embed_locale_sections!("es"),
            Locale::De => embed_locale_sections!("de"),
            Locale::Ko => embed_locale_sections!("ko"),
            Locale::Fr => embed_locale_sections!("fr"),
            Locale::Ru => embed_locale_sections!("ru"),
            Locale::Tr => embed_locale_sections!("tr"),
            Locale::PtBr => embed_locale_sections!("pt-BR"),
            Locale::He => embed_locale_sections!("he"),
            Locale::Uk => embed_locale_sections!("uk"),
            Locale::Ar => embed_locale_sections!("ar"),
        };
        parse_embedded_sections(locale, sections)
    })
}

pub(crate) fn lookup_in(locale: Locale, key: &'static str) -> &'static str {
    #[cfg(not(test))]
    if let Some(override_text) = external::lookup(locale.tag(), key) {
        return override_text;
    }
    if let Some(&text) = embedded_catalog(locale).get(key) {
        return text;
    }
    if locale != Locale::En {
        if let Some(&fallback) = embedded_catalog(Locale::En).get(key) {
            return fallback;
        }
    }
    key
}

#[inline]
pub(crate) fn lookup(key: &'static str) -> &'static str {
    lookup_in(current(), key)
}

pub(crate) fn render(template: &str, args: &[(&str, &dyn Display)]) -> String {
    let mut out = String::with_capacity(template.len() + 16);
    let mut rest = template;
    while let Some(start) = rest.find('{') {
        out.push_str(&rest[..start]);
        let tail = &rest[start + 1..];
        let matched = tail.find('}').and_then(|end| {
            args.iter()
                .find(|(name, _)| *name == &tail[..end])
                .map(|(_, val)| (*val, end))
        });
        match matched {
            Some((value, end)) => {
                out.push_str(&value.to_string());
                rest = &tail[end + 1..];
            }
            None => {
                out.push('{');
                rest = tail;
            }
        }
    }
    out.push_str(rest);
    out
}

#[inline]
pub(crate) fn format_lookup(key: &'static str, args: &[(&str, &dyn Display)]) -> String {
    fill(lookup(key), args)
}

/// [`render`], keeping each value whole inside an embedded right-to-left line:
/// without its own isolate (FSI … PDI) "0 B" comes out as "B 0".
fn fill(template: &str, args: &[(&str, &dyn Display)]) -> String {
    if !template.starts_with('\u{202b}') {
        return render(template, args);
    }
    let values: Vec<_> = args
        .iter()
        .map(|(name, value)| (*name, format!("\u{2068}{value}\u{2069}")))
        .collect();
    let isolated: Vec<(&str, &dyn Display)> = values
        .iter()
        .map(|(name, value)| (*name, value as &dyn Display))
        .collect();
    render(template, &isolated)
}

/// Typed key declarations resolved from embedded/external JSON catalogs.
macro_rules! catalog {
    (namespace = $ns:literal; $($(#[$meta:meta])* $key:ident $(($($arg:ident),+ $(,)?))?;)+) => {
        $(
            $crate::i18n::catalog!(@entry $ns, $(#[$meta])* $key $(($($arg),+))?);
        )+
        #[cfg(test)]
        #[test]
        fn catalog_pairs_are_complete() {
            $(
                $(#[$meta])*
                $crate::i18n::tests::check_json_key(
                    concat!($ns, ".", stringify!($key)),
                    &[$($(stringify!($arg)),+)?],
                );
            )+
        }
    };
    (@entry $ns:literal, $(#[$meta:meta])* $key:ident) => {
        $(#[$meta])*
        #[cfg_attr(not(feature = "console"), allow(dead_code))]
        pub(crate) fn $key() -> &'static str {
            $crate::i18n::lookup(concat!($ns, ".", stringify!($key)))
        }
    };
    (@entry $ns:literal, $(#[$meta:meta])* $key:ident($($arg:ident),+)) => {
        $(#[$meta])*
        #[cfg_attr(not(feature = "console"), allow(dead_code))]
        pub(crate) fn $key($($arg: impl ::std::fmt::Display),+) -> String {
            $crate::i18n::format_lookup(
                concat!($ns, ".", stringify!($key)),
                &[$((stringify!($arg), &$arg as &dyn ::std::fmt::Display)),+],
            )
        }
    };
}
pub(crate) use catalog;

pub(crate) mod cli;
pub(crate) mod encryption;
pub(crate) mod ipc;
pub(crate) mod problem;
pub(crate) mod runtime;
pub(crate) mod web;

#[cfg(feature = "console")]
pub(crate) mod batch_io;
#[cfg(feature = "console")]
pub(crate) mod chains;
#[cfg(feature = "console")]
pub(crate) mod common;
#[cfg(feature = "console")]
pub(crate) mod connections;
#[cfg(feature = "console")]
pub(crate) mod desk;
#[cfg(feature = "console")]
pub(crate) mod engines;
#[cfg(feature = "console")]
pub(crate) mod fakeip;
#[cfg(feature = "console")]
pub(crate) mod ip_info;
#[cfg(feature = "console")]
pub(crate) mod logs;
#[cfg(feature = "console")]
pub(crate) mod nodes;
#[cfg(feature = "console")]
pub(crate) mod overview;
#[cfg(feature = "console")]
pub(crate) mod port_lookup;
#[cfg(feature = "console")]
pub(crate) mod ports;
#[cfg(feature = "console")]
pub(crate) mod profiles;
#[cfg(feature = "console")]
pub(crate) mod protection;
#[cfg(feature = "console")]
pub(crate) mod rule_data;
#[cfg(feature = "console")]
pub(crate) mod rule_editor;
#[cfg(feature = "console")]
pub(crate) mod rules;
#[cfg(feature = "console")]
pub(crate) mod settings;
#[cfg(feature = "console")]
pub(crate) mod shell;
#[cfg(feature = "console")]
pub(crate) mod startup_scripts;
#[cfg(feature = "console")]
pub(crate) mod tools;
#[cfg(feature = "console")]
pub(crate) mod tun_modal;
#[cfg(feature = "console")]
pub(crate) mod update;
#[cfg(feature = "console")]
pub(crate) mod upstream_auth;
#[cfg(feature = "console")]
pub(crate) mod wifi;

#[cfg(test)]
mod tests;
