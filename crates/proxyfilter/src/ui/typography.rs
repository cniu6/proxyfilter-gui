//! The application font stack, applied on the shell root and display headings.
use gpui_kit::{Font, FontFallbacks, FontFeatures, FontStyle, FontWeight};
use std::sync::Arc;

/// Chinese fallback that matches the platform UI font better than a Japanese default.
fn cjk_fallback() -> &'static str {
    if crate::core::os_is("linux") {
        "Noto Sans CJK SC"
    } else if crate::core::os_is("macos") {
        "PingFang SC"
    } else {
        "Microsoft YaHei UI"
    }
}

/// Windows 11 Segoe UI Variable optical text/display families.
const VARIABLE_TEXT: &str = "Segoe UI Variable Text";
const VARIABLE_DISPLAY: &str = "Segoe UI Variable Display";

/// The family present on Windows 10 and every earlier release.
const SEGOE_UI: &str = "Segoe UI";
/// Linux desktops normally carry these through fontconfig; DejaVu is the last resort.
const LINUX_UI: &str = "Noto Sans";
const LINUX_FALLBACK: &str = "DejaVu Sans";
/// macOS virtual family mapped by GPUI/CoreText to native San Francisco UI typography.
#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
const MACOS_UI: &str = ".SystemUIFont";

#[cfg(target_arch = "wasm32")]
fn variable_installed() -> bool {
    crate::core::host().variable_font
}

#[cfg(windows)]
fn variable_installed() -> bool {
    let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".to_owned());
    std::path::Path::new(&root)
        .join("Fonts")
        .join("SegUIVar.ttf")
        .is_file()
}

#[cfg(not(any(windows, target_arch = "wasm32")))]
fn variable_installed() -> bool {
    false
}

/// On Linux a bracket is only turned the right way round in Hebrew and Arabic
/// when it is shaped with the letters beside it, so those languages lead with a
/// family that has both. DirectWrite and CoreText do this across fonts.
#[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
fn linux_family(right_to_left: bool) -> &'static str {
    if right_to_left {
        LINUX_FALLBACK
    } else {
        LINUX_UI
    }
}

/// Shared font stack for UI copy; digits are tabular in every weight.
pub(super) fn font() -> Font {
    Font {
        family: if crate::core::os_is("linux") {
            linux_family(crate::i18n::current().is_rtl())
        } else if crate::core::os_is("macos") {
            MACOS_UI
        } else if variable_installed() {
            VARIABLE_TEXT
        } else {
            SEGOE_UI
        }
        .into(),
        features: FontFeatures(Arc::new(vec![("tnum".to_owned(), 1)])),
        fallbacks: Some(FontFallbacks::from_fonts(if crate::core::os_is("linux") {
            vec![
                LINUX_FALLBACK.to_owned(),
                cjk_fallback().to_owned(),
                "Noto Sans CJK TC".to_owned(),
                "Noto Sans CJK JP".to_owned(),
                "Noto Sans CJK KR".to_owned(),
                "Noto Sans Hebrew".to_owned(),
                "Noto Sans Arabic".to_owned(),
                "WenQuanYi Micro Hei".to_owned(),
            ]
        } else if crate::core::os_is("macos") {
            vec![
                cjk_fallback().to_owned(),
                "PingFang TC".to_owned(),
                "Hiragino Sans".to_owned(),
                "Apple SD Gothic Neo".to_owned(),
                "Arial Hebrew".to_owned(),
                "Geeza Pro".to_owned(),
            ]
        } else {
            vec![
                SEGOE_UI.to_owned(),
                cjk_fallback().to_owned(),
                "Malgun Gothic".to_owned(),
            ]
        })),
        weight: FontWeight::default(),
        style: FontStyle::default(),
    }
}

/// Display optical size for large headings and KPI numbers.
pub(super) fn display_family() -> &'static str {
    if crate::core::os_is("linux") {
        linux_family(crate::i18n::current().is_rtl())
    } else if crate::core::os_is("macos") {
        MACOS_UI
    } else if variable_installed() {
        VARIABLE_DISPLAY
    } else {
        SEGOE_UI
    }
}

#[cfg(test)]
mod tests {
    use super::{cjk_fallback, font, MACOS_UI, SEGOE_UI, VARIABLE_TEXT};

    #[test]
    fn digits_are_tabular_and_chinese_never_falls_to_a_japanese_font() {
        let font = font();
        assert!(font
            .features
            .tag_value_list()
            .iter()
            .any(|(tag, value)| tag == "tnum" && *value == 1));
        let fallbacks = font
            .fallbacks
            .expect("a fallback list")
            .fallback_list()
            .to_vec();
        assert!(fallbacks.iter().any(|family| family == cjk_fallback()));
        if crate::core::os_is("linux") {
            assert!(fallbacks
                .iter()
                .any(|family| family == super::LINUX_FALLBACK));
        } else if crate::core::os_is("macos") {
            assert_eq!(fallbacks.first().map(String::as_str), Some("PingFang SC"));
        } else {
            assert!(fallbacks.iter().any(|family| family == SEGOE_UI));
        }
        assert!(!fallbacks.iter().any(|family| family.contains("Yu Gothic")));
    }

    #[test]
    fn right_to_left_languages_lead_with_a_family_that_has_their_brackets() {
        assert_eq!(super::linux_family(false), super::LINUX_UI);
        assert_eq!(super::linux_family(true), super::LINUX_FALLBACK);
    }

    #[test]
    fn the_primary_family_is_a_platform_ui_flavour() {
        let family = font().family.to_string();
        if crate::core::os_is("linux") {
            assert_eq!(family, super::LINUX_UI);
        } else if crate::core::os_is("macos") {
            assert_eq!(family, MACOS_UI);
        } else {
            assert!(family == VARIABLE_TEXT || family == SEGOE_UI, "{family}");
        }
    }
}
