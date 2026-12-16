//! The application font stack, applied on the shell root and display headings.
use gpui_kit::{Font, FontFallbacks, FontFeatures, FontStyle, FontWeight};
use std::sync::Arc;

/// Chinese fallback that matches the platform UI font better than a Japanese default.
#[cfg(target_os = "linux")]
const CJK_FALLBACK: &str = "Noto Sans CJK SC";
#[cfg(not(target_os = "linux"))]
const CJK_FALLBACK: &str = "Microsoft YaHei UI";

/// Windows 11 Segoe UI Variable optical text/display families.
const VARIABLE_TEXT: &str = "Segoe UI Variable Text";
const VARIABLE_DISPLAY: &str = "Segoe UI Variable Display";

/// The family present on Windows 10 and every earlier release.
const SEGOE_UI: &str = "Segoe UI";
/// Linux desktops normally carry these through fontconfig; DejaVu is the last resort.
const LINUX_UI: &str = "Noto Sans";
const LINUX_FALLBACK: &str = "DejaVu Sans";

#[cfg(windows)]
fn variable_installed() -> bool {
    let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".to_owned());
    std::path::Path::new(&root)
        .join("Fonts")
        .join("SegUIVar.ttf")
        .is_file()
}

#[cfg(not(windows))]
fn variable_installed() -> bool {
    false
}

/// Shared font stack for UI copy; digits are tabular in every weight.
pub(super) fn font() -> Font {
    Font {
        family: if cfg!(target_os = "linux") {
            LINUX_UI
        } else if variable_installed() {
            VARIABLE_TEXT
        } else {
            SEGOE_UI
        }
        .into(),
        features: FontFeatures(Arc::new(vec![("tnum".to_owned(), 1)])),
        fallbacks: Some(FontFallbacks::from_fonts(if cfg!(target_os = "linux") {
            vec![
                LINUX_FALLBACK.to_owned(),
                CJK_FALLBACK.to_owned(),
                "WenQuanYi Micro Hei".to_owned(),
            ]
        } else {
            vec![SEGOE_UI.to_owned(), CJK_FALLBACK.to_owned()]
        })),
        weight: FontWeight::default(),
        style: FontStyle::default(),
    }
}

/// Display optical size for large headings and KPI numbers.
pub(super) fn display_family() -> &'static str {
    if cfg!(target_os = "linux") {
        LINUX_UI
    } else if variable_installed() {
        VARIABLE_DISPLAY
    } else {
        SEGOE_UI
    }
}

#[cfg(test)]
mod tests {
    use super::{font, CJK_FALLBACK, SEGOE_UI, VARIABLE_TEXT};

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
        assert!(fallbacks.iter().any(|family| family == CJK_FALLBACK));
        if cfg!(target_os = "linux") {
            assert!(fallbacks
                .iter()
                .any(|family| family == super::LINUX_FALLBACK));
        } else {
            assert!(fallbacks.iter().any(|family| family == SEGOE_UI));
        }
        assert!(!fallbacks.iter().any(|family| family.contains("Yu Gothic")));
    }

    #[test]
    fn the_primary_family_is_a_platform_ui_flavour() {
        let family = font().family.to_string();
        if cfg!(target_os = "linux") {
            assert_eq!(family, super::LINUX_UI);
        } else {
            assert!(family == VARIABLE_TEXT || family == SEGOE_UI, "{family}");
        }
    }
}
