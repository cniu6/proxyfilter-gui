//! How wide text is, so that a column can be made as wide as what it shows.
//!
//! Widths are added up glyph by glyph and remembered, which is exact enough for
//! a column and cheap enough to do on every frame.
use gpui_kit::*;
use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::HashMap;

/// Only this many of the longest-looking texts are measured.
const CANDIDATES: usize = 6;

thread_local! {
    static GLYPHS: RefCell<HashMap<(char, u32), f32>> = RefCell::default();
}

/// The width of one line of `text` in the interface font.
pub(crate) fn text(cx: &App, text: &str, size: Pixels) -> f32 {
    let system = cx.text_system();
    let font = system.resolve_font(&crate::ui::typography::font());
    let key = f32::from(size).to_bits();
    GLYPHS.with(|glyphs| {
        let mut glyphs = glyphs.borrow_mut();
        text.chars()
            .map(|ch| {
                cache_glyph(&mut glyphs, (ch, key), || {
                    f32::from(system.layout_width(font, size, ch))
                })
            })
            .sum()
    })
}

const MAX_GLYPHS: usize = 8192;

fn cache_glyph(
    glyphs: &mut HashMap<(char, u32), f32>,
    key: (char, u32),
    measure: impl FnOnce() -> f32,
) -> f32 {
    if let Some(&cached) = glyphs.get(&key) {
        return cached;
    }
    if glyphs.len() >= MAX_GLYPHS {
        glyphs.clear();
    }
    let width = measure();
    glyphs.insert(key, width);
    width
}

/// A guess at the width in half-widths: enough to tell long texts from short.
fn rough(text: &str) -> usize {
    text.chars().map(|c| if c.is_ascii() { 1 } else { 2 }).sum()
}

/// The widest of many cell texts.
pub(crate) fn widest<'a>(
    cx: &App,
    texts: impl IntoIterator<Item = Cow<'a, str>>,
    size: Pixels,
) -> f32 {
    let mut longest: Vec<(usize, Cow<'a, str>)> = Vec::with_capacity(CANDIDATES + 1);
    for item in texts {
        let length = rough(&item);
        if longest.len() == CANDIDATES && longest[CANDIDATES - 1].0 >= length {
            continue;
        }
        let at = longest.partition_point(|(other, _)| *other >= length);
        longest.insert(at, (length, item));
        longest.truncate(CANDIDATES);
    }
    longest
        .iter()
        .map(|(_, item)| text(cx, item, size))
        .fold(0., f32::max)
}

#[cfg(test)]
mod tests {
    use super::{cache_glyph, rough, MAX_GLYPHS};
    use core::prelude::v1::test;
    use std::collections::HashMap;

    #[test]
    fn wide_characters_count_double() {
        assert_eq!(rough("abc"), 3);
        assert_eq!(rough("代理a"), 5);
    }

    #[test]
    fn glyph_cache_stays_bounded_under_distinct_codepoints() {
        let mut glyphs = HashMap::new();
        for code in 0u32..(MAX_GLYPHS as u32 + 512) {
            let ch = char::from_u32(0x4E00 + code).unwrap_or('?');
            let _ = cache_glyph(&mut glyphs, (ch, 13), || 12.0);
            assert!(glyphs.len() <= MAX_GLYPHS);
        }
    }
}
