//! Wrapping text that may be read right to left.
//!
//! The text layout underneath breaks a line after it has been put into visual
//! order, so a Hebrew or Arabic paragraph would lose its first words or read
//! bottom to top. [`prose`] breaks such text in reading order itself, one
//! shaped line at a time. Left-to-right text is handed on untouched.

use gpui_kit::*;
use std::{cell::RefCell, rc::Rc};

const EMBED: char = '\u{202b}';
const POP_EMBED: char = '\u{202c}';

/// A paragraph inside a box that may be narrower than it.
pub(crate) fn prose(text: impl Into<SharedString>) -> AnyElement {
    let text = text.into();
    if text.chars().any(is_right_to_left) {
        Prose { text }.into_any_element()
    } else {
        text.into_any_element()
    }
}

fn is_right_to_left(c: char) -> bool {
    matches!(c, '\u{0590}'..='\u{08ff}' | '\u{fb1d}'..='\u{fdff}' | '\u{fe70}'..='\u{fefc}')
}

/// The words of one paragraph in reading order. A space inside an isolated
/// value ("0 B") does not separate words, so its marks stay paired.
fn words(paragraph: &str) -> Vec<String> {
    let mut out = vec![String::new()];
    let mut isolated = 0u32;
    for c in paragraph.chars() {
        match c {
            EMBED | POP_EMBED => {}
            ' ' if isolated == 0 => out.push(String::new()),
            _ => {
                match c {
                    '\u{2066}'..='\u{2068}' => isolated += 1,
                    '\u{2069}' => isolated = isolated.saturating_sub(1),
                    _ => {}
                }
                if let Some(word) = out.last_mut() {
                    word.push(c);
                }
            }
        }
    }
    out.retain(|word| !word.is_empty());
    out
}

fn embedded(line: &str) -> String {
    format!("{EMBED}{line}{POP_EMBED}")
}

/// Fill lines in reading order. `fits` says whether a line has room.
fn break_lines(text: &str, fits: impl Fn(&str) -> bool) -> Vec<String> {
    let mut lines = Vec::new();
    for paragraph in text.split('\n') {
        let mut line = String::new();
        for word in words(paragraph) {
            if line.is_empty() {
                line = word;
                continue;
            }
            let longer = format!("{line} {word}");
            if fits(&embedded(&longer)) {
                line = longer;
            } else {
                lines.push(embedded(&line));
                line = word;
            }
        }
        lines.push(embedded(&line));
    }
    lines
}

struct Prose {
    text: SharedString,
}

#[derive(Default)]
struct Shaped {
    lines: Vec<ShapedLine>,
    line_height: Pixels,
    align: TextAlign,
}

struct Layout(Rc<RefCell<Shaped>>);

impl Element for Prose {
    type RequestLayoutState = Layout;
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        _: &mut App,
    ) -> (LayoutId, Layout) {
        let style = window.text_style();
        let font_size = style.font_size.to_pixels(window.rem_size());
        let line_height = style
            .line_height
            .to_pixels(font_size.into(), window.rem_size())
            .round();
        let shaped = Rc::new(RefCell::new(Shaped::default()));
        let result = shaped.clone();
        let text = self.text.clone();
        let layout = window.request_measured_layout(
            gpui_kit::Style::default(),
            move |known, available, window, _| {
                let limit = known.width.or(match available.width {
                    AvailableSpace::Definite(width) => Some(width),
                    AvailableSpace::MinContent => Some(px(0.)),
                    AvailableSpace::MaxContent => None,
                });
                let shape = |line: &str| {
                    let run = TextRun {
                        len: line.len(),
                        font: style.font(),
                        color: style.color,
                        background_color: None,
                        underline: None,
                        strikethrough: None,
                    };
                    window.text_system().shape_line(
                        SharedString::from(line.to_owned()),
                        font_size,
                        &[run],
                        None,
                    )
                };
                let lines: Vec<ShapedLine> = break_lines(&text, |line| {
                    limit.is_none_or(|limit| shape(line).width() <= limit)
                })
                .iter()
                .map(|line| shape(line))
                .collect();
                let width = lines
                    .iter()
                    .fold(px(0.), |widest, line| widest.max(line.width()))
                    .ceil();
                let height = line_height * lines.len();
                *result.borrow_mut() = Shaped {
                    lines,
                    line_height,
                    align: style.text_align,
                };
                size(known.width.unwrap_or(width), height)
            },
        );
        (layout, Layout(shaped))
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut Layout,
        _: &mut Window,
        _: &mut App,
    ) {
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        layout: &mut Layout,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let shaped = layout.0.borrow();
        let mut origin = bounds.origin;
        for line in &shaped.lines {
            // A line that fails to paint leaves a gap; there is nothing to retry.
            let _ = line.paint(
                origin,
                shaped.line_height,
                shaped.align,
                Some(bounds.size.width),
                window,
                cx,
            );
            origin.y += shaped.line_height;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{break_lines, prose, words};

    #[test]
    fn lines_fill_in_reading_order_and_keep_their_direction() {
        let visible = |line: &str| line.chars().count() - 2;
        let lines = break_lines("\u{202b}אבג דהו זחט\u{202c}", |line| {
            visible(line) <= 7
        });
        assert_eq!(lines, ["\u{202b}אבג דהו\u{202c}", "\u{202b}זחט\u{202c}"]);
        let two = break_lines("אבג\nדהו", |_| true);
        assert_eq!(two.len(), 2);
    }

    #[test]
    fn an_isolated_value_stays_on_one_line() {
        assert_eq!(
            words("\u{202b}סה \u{2068}0 B\u{2069}.\u{202c}"),
            ["סה", "\u{2068}0 B\u{2069}."]
        );
    }

    #[test]
    fn left_to_right_text_is_left_to_the_platform() {
        // Only checks that building either kind of element is possible.
        let _ = prose("plain");
        let _ = prose("\u{202b}אבג\u{202c}");
    }
}
