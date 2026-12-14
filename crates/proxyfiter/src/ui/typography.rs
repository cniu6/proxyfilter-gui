//! The application font stack, applied once on the shell root.
//!
//! Windows 11 draws its own UI in Segoe UI Variable; Windows 10 only has
//! Segoe UI. Both are probed at runtime, because asking for a family that is
//! not installed leaves GPUI to pick something arbitrary, which is worse than
//! the older Segoe UI it would otherwise get.
//!
//! Two details make text feel native and stop numbers from shifting:
//! - `Microsoft YaHei UI` is an explicit fallback, so Chinese on an
//!   English-locale system never lands in Yu Gothic UI (the usual default),
//!   whose glyphs and line height look wrong beside Segoe.
//! - `tnum` is enabled, so every digit in a live counter, a duration or a byte
//!   rate keeps one advance width. Without it the whole row twitches each time
//!   a sample changes.
use gpui_kit::{Font, FontFallbacks, FontFeatures, FontStyle, FontWeight};
use std::sync::Arc;

/// Chinese fallback that matches Segoe's weight and x-height far better than
/// the Japanese default.
const CJK_FALLBACK: &str = "Microsoft YaHei UI";

/// The family name Windows 11 reports for Segoe UI Variable's text optical size.
const VARIABLE_TEXT: &str = "Segoe UI Variable Text";

/// The family present on Windows 10 and every earlier release.
const SEGOE_UI: &str = "Segoe UI";

fn variable_installed() -> bool {
    let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".to_owned());
    std::path::Path::new(&root)
        .join("Fonts")
        .join("SegUIVar.ttf")
        .is_file()
}

/// The font for the whole shell. Digits are tabular in every weight; the text
/// family is the newest Segoe this machine actually has.
pub(super) fn font() -> Font {
    Font {
        family: if variable_installed() {
            VARIABLE_TEXT
        } else {
            SEGOE_UI
        }
        .into(),
        features: FontFeatures(Arc::new(vec![("tnum".to_owned(), 1)])),
        fallbacks: Some(FontFallbacks::from_fonts(vec![
            SEGOE_UI.to_owned(),
            CJK_FALLBACK.to_owned(),
        ])),
        weight: FontWeight::default(),
        style: FontStyle::default(),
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
        assert!(fallbacks.iter().any(|family| family == SEGOE_UI));
        assert!(!fallbacks.iter().any(|family| family.contains("Yu Gothic")));
    }

    #[test]
    fn the_primary_family_is_a_segoe_ui_flavour() {
        let family = font().family.to_string();
        assert!(family == VARIABLE_TEXT || family == SEGOE_UI, "{family}");
    }
}
