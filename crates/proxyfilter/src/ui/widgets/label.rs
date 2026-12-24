//! A one-line label whose *ink* is centred in its line box.
//!
//! GPUI places a line's baseline at half-leading plus the line's ascent, and
//! that ascent and descent are the largest of every font in the line,
//! fallbacks included. A Chinese label therefore picks up the CJK font's tall
//! ascent and deep descent, and the ideographs end up 1 to 2 px below the
//! middle of a 32 px button, while the icon beside them is centred. Controls
//! draw their labels with [`label`], which looks at the glyphs it actually
//! shaped and moves the line so that their box is centred: Latin from the
//! baseline to the font's cap height, ideographs from just below the baseline
//! to near the top of their em box. Latin descenders (`g`, `p`) are left out,
//! as a designer centres the capitals, not the tails.
use gpui_kit::*;
use std::panic;

/// A centred label; styles set on it (text size, colour) refine its text.
pub(crate) fn label(text: impl Into<SharedString>) -> Label {
    Label {
        text: text.into(),
        style: StyleRefinement::default(),
    }
}

pub(crate) struct Label {
    text: SharedString,
    style: StyleRefinement,
}

pub(crate) struct Shaped {
    line: ShapedLine,
    line_height: Pixels,
    shift: Pixels,
}

impl Styled for Label {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl Element for Label {
    type RequestLayoutState = Option<Shaped>;
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = Style::default();
        style.refine(&self.style);
        let refinement = style.text_style().cloned();
        let text = self.text.clone();
        let shaped = window.with_text_style(refinement, |window| {
            let style = window.text_style();
            let rem = window.rem_size();
            let size = style.font_size.to_pixels(rem);
            let line_height = style.line_height_in_pixels(rem);
            let line = window.text_system().shape_line(
                text.clone(),
                size,
                &[style.to_run(text.len())],
                None,
            );
            let shift = optical_shift(&line, &text, size, line_height, window);
            Shaped {
                line,
                line_height,
                shift,
            }
        });
        style.size.width = shaped.line.width.into();
        style.size.height = shaped.line_height.into();
        style.flex_shrink = 0.;
        let layout = window.request_layout(style, [], cx);
        (layout, Some(shaped))
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _state: &mut Self::RequestLayoutState,
        _window: &mut Window,
        _cx: &mut App,
    ) {
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        state: &mut Self::RequestLayoutState,
        _prepaint: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some(shaped) = state.take() {
            let origin = point(bounds.origin.x, bounds.origin.y + shaped.shift);
            let _ = shaped.line.paint(
                origin,
                shaped.line_height,
                TextAlign::Left,
                None,
                window,
                cx,
            );
        }
    }
}

/// Room a label takes at 13 to 14 px, before it is laid out: ideographs are
/// square, Latin glyphs about half that. Rounded up, so a layout planned with
/// it never cuts a name.
pub(crate) fn planned_width(text: &str) -> f32 {
    text.chars()
        // Direction marks around right-to-left text take no room.
        .filter(|c| !matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
        .map(|c| if c as u32 > 0x2e80 { 14.2 } else { 8. })
        .sum()
}

/// Ideographs, kana and Hangul fill the em box down to below the baseline.
fn is_cjk(c: char) -> bool {
    matches!(c as u32,
        0x2E80..=0x9FFF | 0xAC00..=0xD7AF | 0xF900..=0xFAFF | 0xFF00..=0xFFEF)
}

/// Where an ideograph's ink sits, as fractions of the font size above the
/// baseline: CJK fonts draw ideographs in an em box from 0.12 em below the
/// baseline to 0.88 em above it, with the ink inset a little from that box.
const CJK_INK_TOP: f32 = 0.83;
const CJK_INK_BOTTOM: f32 = -0.07;

/// How far to move the line down (negative: up) so the glyphs are centred.
/// Latin glyphs span baseline to cap height, read from each font's own
/// metrics; ideographs span [`CJK_INK_BOTTOM`] to [`CJK_INK_TOP`].
fn optical_shift(
    line: &ShapedLine,
    text: &str,
    size: Pixels,
    line_height: Pixels,
    window: &Window,
) -> Pixels {
    let system = window.text_system();
    let (mut top, mut bottom) = (Pixels::ZERO, Pixels::ZERO);
    for run in &line.runs {
        for glyph in &run.glyphs {
            let Some(c) = text.get(glyph.index..).and_then(|s| s.chars().next()) else {
                continue;
            };
            if c.is_whitespace() {
                continue;
            }
            if is_cjk(c) {
                top = top.max(size * CJK_INK_TOP);
                bottom = bottom.min(size * CJK_INK_BOTTOM);
            } else {
                top = top.max(system.cap_height(run.font_id, size));
            }
        }
    }
    if top == Pixels::ZERO {
        return Pixels::ZERO;
    }
    centre_shift(line_height, line.ascent, line.descent, top, bottom)
}

/// GPUI's baseline is half-leading plus ascent; move it so that the ink box
/// `[bottom, top]` (above the baseline) lands on the line box's middle.
fn centre_shift(
    line_height: Pixels,
    ascent: Pixels,
    descent: Pixels,
    top: Pixels,
    bottom: Pixels,
) -> Pixels {
    let baseline = (line_height - ascent - descent) / 2. + ascent;
    let ink_middle = baseline - (top + bottom) / 2.;
    line_height / 2. - ink_middle
}

#[cfg(test)]
mod tests {
    use super::{centre_shift, is_cjk, CJK_INK_BOTTOM, CJK_INK_TOP};
    use gpui_kit::px;

    #[test]
    fn ideographs_count_as_cjk_and_latin_does_not() {
        assert!(is_cjk('配') && is_cjk('（') && is_cjk('の'));
        assert!(!is_cjk('M') && !is_cjk('g') && !is_cjk('·'));
    }

    #[test]
    fn a_cjk_fallbacks_deep_descent_is_undone() {
        // 13 px Chinese with a Noto/YaHei-like line: ascent 1.16 em, descent
        // 0.288 em. Unshifted, the ideographs sit below the middle; the shift
        // moves them up by that much and leaves their box centred.
        let size = 13.;
        let (lh, asc, desc) = (px(16.), px(size * 1.16), px(size * 0.288));
        let (top, bottom) = (px(size * CJK_INK_TOP), px(size * CJK_INK_BOTTOM));
        let shift = centre_shift(lh, asc, desc, top, bottom);
        assert!(shift < px(0.) && shift > px(-1.5));
        let baseline = (lh - asc - desc) / 2. + asc + shift;
        let middle = baseline - (top + bottom) / 2.;
        assert!((f32::from(middle) - 8.).abs() < 1e-3);
        // Ink that already sits on the middle is left alone.
        let even = centre_shift(px(20.), px(10.), px(0.), px(10.), px(0.));
        assert!(f32::from(even).abs() < 1e-3);
    }
}
