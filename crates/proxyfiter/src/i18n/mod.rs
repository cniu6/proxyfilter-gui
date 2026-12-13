//! The app owns one display language, shared by the CLI, all windows and workers.
//! Keep data and protocol identifiers out of catalogs. Translate only on display.
use proxyfiter_core::Language;
#[cfg(not(test))]
use std::sync::atomic::{AtomicBool, Ordering};

/// The language in use, distinct from the stored choice to follow the system.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Locale {
    En,
    Zh,
}

impl Locale {
    fn resolve(preference: Language, system: Option<&str>) -> Self {
        match preference {
            Language::En => Self::En,
            Language::Zh => Self::Zh,
            Language::System => {
                // Use the first UI language, not the region or keyboard layout. A
                // Chinese UI uses our simplified catalog even on zh-Hant systems.
                let language = system
                    .unwrap_or_default()
                    .trim()
                    .split(['-', '_', '.', '@'])
                    .next()
                    .unwrap_or_default();
                if language.eq_ignore_ascii_case("zh") {
                    Self::Zh
                } else {
                    Self::En
                }
            }
        }
    }

    #[cfg(any(feature = "desktop", test))]
    pub(crate) fn tag(self) -> &'static str {
        match self {
            Self::En => "en",
            Self::Zh => "zh-CN",
        }
    }
}

// One bit is enough for two catalogs; no locks, files or OS lookups on repaint.
#[cfg(not(test))]
static CHINESE: AtomicBool = AtomicBool::new(false);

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
    if CHINESE.load(Ordering::Relaxed) {
        Locale::Zh
    } else {
        Locale::En
    }
}

/// Called at startup and on the GPUI thread only after the preference was saved.
pub(crate) fn activate(preference: Language) -> Locale {
    let system = if preference == Language::System {
        sys_locale::get_locale()
    } else {
        None
    };
    let locale = Locale::resolve(preference, system.as_deref());
    #[cfg(not(test))]
    CHINESE.store(locale == Locale::Zh, Ordering::Relaxed);
    #[cfg(test)]
    TEST_LOCALE.set(locale);
    #[cfg(all(feature = "desktop", not(test)))]
    gpui_kit::component::set_locale(locale.tag());
    locale
}

#[cfg(test)]
pub(crate) fn with_locale<T>(locale: Locale, f: impl FnOnce() -> T) -> T {
    struct Restore(Locale);
    impl Drop for Restore {
        fn drop(&mut self) {
            TEST_LOCALE.set(self.0);
        }
    }
    let _guard = Restore(TEST_LOCALE.replace(locale));
    f()
}

/// The key is a Rust function: both catalogs must exist, share the same arguments
/// and compile. No key strings, runtime template parser or translation of user data.
macro_rules! catalog {
    ($($(#[$meta:meta])* $key:ident $(($($arg:ident),+ $(,)?))? = $en:literal, $zh:literal;)+) => {
        $(
            $crate::i18n::catalog!(@entry $(#[$meta])* $key $(($($arg),+))? = $en, $zh);
        )+
        #[cfg(test)]
        #[test]
        fn catalog_pairs_are_complete() {
            $(
                $crate::i18n::tests::check_pair(module_path!(), stringify!($key), $en, $zh);
            )+
        }
    };
    (@entry $(#[$meta:meta])* $key:ident = $en:literal, $zh:literal) => {
        $(#[$meta])*
        pub(crate) fn $key() -> &'static str {
            match $crate::i18n::current() {
                $crate::i18n::Locale::Zh if !$zh.is_empty() => $zh,
                _ => $en,
            }
        }
    };
    (@entry $(#[$meta:meta])* $key:ident($($arg:ident),+) = $en:literal, $zh:literal) => {
        $(#[$meta])*
        pub(crate) fn $key($($arg: impl ::std::fmt::Display),+) -> String {
            match $crate::i18n::current() {
                $crate::i18n::Locale::Zh if !$zh.is_empty() => format!($zh, $($arg = $arg),+),
                _ => format!($en, $($arg = $arg),+),
            }
        }
    };
}
pub(crate) use catalog;

pub(crate) mod cli;
pub(crate) mod problem;
pub(crate) mod runtime;

#[cfg(feature = "desktop")]
pub(crate) mod common;
#[cfg(feature = "desktop")]
pub(crate) mod connections;
#[cfg(feature = "desktop")]
pub(crate) mod engines;
#[cfg(feature = "desktop")]
pub(crate) mod nodes;
#[cfg(feature = "desktop")]
pub(crate) mod overview;
#[cfg(feature = "desktop")]
pub(crate) mod profiles;
#[cfg(feature = "desktop")]
pub(crate) mod protection;
#[cfg(feature = "desktop")]
pub(crate) mod rule_editor;
#[cfg(feature = "desktop")]
pub(crate) mod rules;
#[cfg(feature = "desktop")]
pub(crate) mod settings;
#[cfg(feature = "desktop")]
pub(crate) mod shell;

#[cfg(test)]
mod tests;
