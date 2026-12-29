//! Text entry shared by the listener, rule, probe and node editors.
use super::{components::hint, gate::Edit};
use crate::{i18n::common, problem::Problem};
use gpui_kit::component::{
    button::{Toggle, ToggleVariants},
    input::{InputEvent, InputState},
    theme::ActiveTheme,
    v_flex,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::{
    cell::{Cell, OnceCell},
    rc::Rc,
};

struct Tracker {
    generation: Rc<Cell<u64>>,
    _events: Subscription,
}

/// The entity lives for a whole edit, not one telemetry repaint.
pub(super) struct Field(
    Entity<InputState>,
    OnceCell<Tracker>,
    fn() -> &'static str,
    #[allow(dead_code)] Option<Subscription>,
);

impl Field {
    pub(super) fn new(
        value: impl Into<SharedString>,
        placeholder: fn() -> &'static str,
        window: &mut Window,
        cx: &mut App,
    ) -> Self {
        Self(
            cx.new(|cx| {
                InputState::new(window, cx)
                    .default_value(value)
                    .placeholder(placeholder())
            }),
            OnceCell::new(),
            placeholder,
            None,
        )
    }

    /// Digit-only TCP/UDP port input (`0..=9`, at most 5 characters).
    pub(super) fn new_port(
        value: impl Into<SharedString>,
        placeholder: fn() -> &'static str,
        window: &mut Window,
        cx: &mut App,
    ) -> Self {
        Self::new_uint(value, placeholder, 5, window, cx)
    }

    /// Single-token input that strips whitespace and control characters while
    /// preserving IME composition and the caret column.
    pub(super) fn new_no_space(
        value: impl Into<SharedString>,
        placeholder: fn() -> &'static str,
        window: &mut Window,
        cx: &mut App,
    ) -> Self {
        Self::new_sanitized(value, placeholder, sanitize_no_space_text, window, cx)
    }

    /// Hostname or IP input that strips whitespace and control characters
    /// while keeping IME composition intact and preserving the caret column.
    pub(super) fn new_host(
        value: impl Into<SharedString>,
        placeholder: fn() -> &'static str,
        window: &mut Window,
        cx: &mut App,
    ) -> Self {
        Self::new_no_space(value, placeholder, window, cx)
    }

    /// Non-negative ASCII integer input capped at `max_digits`.
    pub(super) fn new_uint(
        value: impl Into<SharedString>,
        placeholder: fn() -> &'static str,
        max_digits: usize,
        window: &mut Window,
        cx: &mut App,
    ) -> Self {
        Self::new_sanitized(
            value,
            placeholder,
            move |raw| sanitize_uint_text(raw, max_digits),
            window,
            cx,
        )
    }

    /// Signed ASCII integer input allowing one optional leading `'-'`, capped at `max_len`.
    pub(super) fn new_int(
        value: impl Into<SharedString>,
        placeholder: fn() -> &'static str,
        max_len: usize,
        window: &mut Window,
        cx: &mut App,
    ) -> Self {
        Self::new_sanitized(
            value,
            placeholder,
            move |raw| sanitize_int_text(raw, max_len),
            window,
            cx,
        )
    }

    fn new_sanitized(
        value: impl Into<SharedString>,
        placeholder: fn() -> &'static str,
        sanitize: impl Fn(&str) -> String + 'static,
        window: &mut Window,
        cx: &mut App,
    ) -> Self {
        let initial: SharedString = value.into();
        let cleaned = sanitize(&initial);
        let entity = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(cleaned)
                .placeholder(placeholder())
        });
        let window_handle = window.window_handle();
        let sub = cx.subscribe(&entity, move |state, event: &InputEvent, cx| {
            if !matches!(event, InputEvent::Change) {
                return;
            }
            let _ = window_handle.update(cx, |_, window, cx| {
                state.update(cx, |input, cx| {
                    if input.marked_text_range(window, cx).is_some() {
                        return;
                    }
                    let raw = input.value();
                    let cleaned = sanitize(&raw);
                    if cleaned != raw.as_ref() {
                        let col = sanitized_cursor_column(&raw, input.cursor(), &sanitize);
                        let focused = input.focus_handle(cx).is_focused(window);
                        input.set_value(cleaned, window, cx);
                        if focused {
                            input.set_cursor_position(
                                gpui_kit::component::input::Position::new(0, col),
                                window,
                                cx,
                            );
                        }
                    }
                });
            });
        });
        Self(entity, OnceCell::new(), placeholder, Some(sub))
    }

    pub(super) fn new_secret(
        value: impl Into<SharedString>,
        placeholder: fn() -> &'static str,
        window: &mut Window,
        cx: &mut App,
    ) -> Self {
        Self(
            cx.new(|cx| {
                let mut state = InputState::new(window, cx)
                    .default_value(value)
                    .placeholder(placeholder());
                state.set_masked(true, window, cx);
                state
            }),
            OnceCell::new(),
            placeholder,
            None,
        )
    }

    /// Repaint hints in place; the value, selection, undo stack and IME belong to the input.
    pub(in crate::ui) fn refresh(&self, window: &mut Window, cx: &mut App) {
        self.0.update(cx, |input, cx| {
            input.set_placeholder((self.2)(), window, cx);
        });
    }

    /// Update the placeholder function (for example when switching protocol).
    pub(in crate::ui) fn set_placeholder(
        &mut self,
        placeholder: fn() -> &'static str,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.2 = placeholder;
        self.refresh(window, cx);
    }

    /// Subscribe only when an input first participates in a reviewed command.
    /// IME marked text may change without a Change event; compare raw data too.
    pub(super) fn checked_edit(&self, window: &mut Window, cx: &mut App) -> Option<Edit> {
        let tracker = self.1.get_or_init(|| {
            let generation = Rc::new(Cell::new(0_u64));
            let edits = Rc::clone(&generation);
            let events = cx.subscribe(&self.0, move |_, event: &InputEvent, _| {
                if matches!(event, InputEvent::Change) {
                    edits.set(edits.get().wrapping_add(1));
                }
            });
            Tracker {
                generation,
                _events: events,
            }
        });
        self.0.update(cx, |input, cx| {
            input.marked_text_range(window, cx).is_none().then(|| Edit {
                field: self.0.entity_id().as_u64(),
                generation: tracker.generation.get(),
                raw: input.value().to_string(),
            })
        })
    }

    pub(super) fn text(&self, cx: &App) -> String {
        self.0.read(cx).value().trim().to_owned()
    }

    /// Exact input text without trimming, for passwords and pre-shared keys.
    pub(super) fn raw_text(&self, cx: &App) -> String {
        self.0.read(cx).value().to_string()
    }

    /// The underlying input entity, for change subscriptions.
    pub(super) fn entity(&self) -> Entity<InputState> {
        self.0.clone()
    }

    /// Append `;`-separated terms, skipping names already present. Returns
    /// false when the current text cannot be parsed; the field keeps its
    /// content and its error chips stay visible.
    pub(super) fn append_terms(
        &self,
        additions: &[String],
        window: &mut Window,
        cx: &mut App,
    ) -> bool {
        match crate::ui::rule_draft::append_terms(&self.text(cx), additions) {
            Ok(text) => {
                self.entity()
                    .update(cx, |state, cx| state.set_value(text, window, cx));
                true
            }
            Err(_) => false,
        }
    }

    /// Remove one term from a `;`-separated field; returns false if unparseable.
    pub(super) fn remove_term(&self, target: &str, window: &mut Window, cx: &mut App) -> bool {
        match crate::ui::rule_draft::remove_term(&self.text(cx), target) {
            Ok(text) => {
                self.entity()
                    .update(cx, |state, cx| state.set_value(text, window, cx));
                true
            }
            Err(_) => false,
        }
    }

    /// Replace the input value while keeping focus/cursor management in InputState.
    pub(super) fn set_text(
        &self,
        value: impl Into<SharedString>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let value: SharedString = value.into();
        self.entity()
            .update(cx, |state, cx| state.set_value(value, window, cx));
    }

    pub(super) fn render(&self, label: &'static str, cx: &App) -> Div {
        v_flex()
            .flex_1()
            .min_w_0()
            .gap_1()
            .child(hint(label, cx))
            .child(crate::ui::widgets::control::input(&self.0, label))
    }

    pub(super) fn render_secret(&self, label: &'static str, cx: &App) -> Div {
        v_flex()
            .flex_1()
            .min_w_0()
            .gap_1()
            .child(hint(label, cx))
            .child(crate::ui::widgets::control::secret_input(&self.0, label))
    }
}

/// One standalone choice chip (a filter chip, a protocol chip, a placement
/// option). It shares the 32 px control height, body text, the segmented
/// track's radius and its checked fill,
/// so a chip row and a segmented row read as one control family. The border
/// is the shared stroke, not the kit's darker input colour, which made chips
/// look like text fields.
pub(super) fn choice(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    active: bool,
    cx: &App,
) -> Toggle {
    let label: SharedString = label.into();
    let theme = cx.theme();
    Toggle::new(id)
        .outline()
        .px_3()
        .child(crate::ui::widgets::label::label(label.clone()).text_size(crate::ui::tokens::BODY))
        .tooltip(label)
        .checked(active)
        .when(active, |chip| {
            chip.bg(crate::ui::palette::checked(cx))
                .border_color(theme.primary.opacity(0.65))
                .text_color(theme.foreground)
        })
}

pub(super) fn sanitize_no_space_text(raw: &str) -> String {
    raw.chars()
        .filter(|c| !c.is_whitespace() && !c.is_control())
        .collect()
}

pub(super) fn sanitize_uint_text(raw: &str, max_digits: usize) -> String {
    raw.chars()
        .filter(|c| c.is_ascii_digit())
        .take(max_digits)
        .collect()
}

pub(super) fn sanitize_int_text(raw: &str, max_len: usize) -> String {
    let mut out = String::new();
    for ch in raw.chars() {
        if out.len() >= max_len {
            break;
        }
        if (ch == '-' && out.is_empty()) || ch.is_ascii_digit() {
            out.push(ch);
        }
    }
    out
}

#[cfg(test)]
pub(super) fn sanitize_host_text(raw: &str) -> String {
    sanitize_no_space_text(raw)
}

#[cfg(test)]
fn sanitize_port_text(raw: &str) -> String {
    sanitize_uint_text(raw, 5)
}

fn sanitized_cursor_column(
    raw: &str,
    cursor_bytes: usize,
    sanitize: &impl Fn(&str) -> String,
) -> u32 {
    let mut end = cursor_bytes.min(raw.len());
    while end > 0 && !raw.is_char_boundary(end) {
        end -= 1;
    }
    sanitize(&raw[..end]).chars().count() as u32
}

pub(super) fn port(value: &str) -> anyhow::Result<u16> {
    value
        .parse::<u16>()
        .ok()
        .filter(|p| *p > 0)
        .ok_or_else(|| Problem::new(common::port_error, "PF8002").into())
}

/// Avoid reusing a deleted node ID: its traffic may still be in the ledger.
pub(super) fn fresh_id(prefix: &str) -> String {
    use web_time::{SystemTime, UNIX_EPOCH};
    let time = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    format!("{prefix}-{:x}", time.as_nanos())
}

#[cfg(test)]
mod tests {
    use super::port;

    #[test]
    fn reject_invalid_targets_before_submit() {
        for invalid in ["", "0", "65536", "1-2", "HTTP"] {
            let error = port(invalid).unwrap_err();
            assert_eq!(super::Problem::from_error(&error).code(), "PF8002");
        }
        assert_eq!(port("65535").unwrap(), 65535);
    }

    #[test]
    fn sanitize_port_keeps_at_most_five_ascii_digits() {
        assert_eq!(super::sanitize_port_text("wedwdc实打实打算"), "");
        assert_eq!(super::sanitize_port_text("1080中文abc"), "1080");
        assert_eq!(super::sanitize_port_text("123456"), "12345");
        assert_eq!(super::sanitize_port_text(" ４４３ 443"), "443");
    }

    #[test]
    fn sanitize_host_strips_spaces_and_controls_and_preserves_caret() {
        assert_eq!(super::sanitize_host_text("g es"), "ges");
        assert_eq!(super::sanitize_host_text(" 127.0.0.1\t\r\n"), "127.0.0.1");
        assert_eq!(
            super::sanitize_host_text("192.168.\u{3000}1.1"),
            "192.168.1.1"
        );
        assert_eq!(super::sanitize_host_text("[::1]"), "[::1]");
        // Caret right after "g e" -> byte index 3 -> cleaned prefix "ge" -> col 2.
        assert_eq!(
            super::sanitized_cursor_column("g es", 3, &super::sanitize_host_text),
            2
        );
        // Multi-byte UTF-8: full-width space is 3 bytes; caret at byte 8 (after "b")
        // lands right after "中文b" (3 chars).
        let mixed = "中\u{3000}文b";
        assert_eq!(
            super::sanitized_cursor_column(mixed, mixed.len(), &super::sanitize_host_text),
            3
        );
        // Port caret after "12 3" -> col 3; mid-char byte snaps down cleanly.
        assert_eq!(
            super::sanitized_cursor_column("12 345", 4, &super::sanitize_port_text),
            3
        );
        assert_eq!(
            super::sanitized_cursor_column("中12", 2, &super::sanitize_port_text),
            0
        );
    }

    #[test]
    fn sanitize_uint_and_int_keep_valid_numbers_and_leading_minus() {
        assert_eq!(super::sanitize_uint_text(" 12a3456 ", 5), "12345");
        assert_eq!(super::sanitize_uint_text("-50ms", 9), "50");
        assert_eq!(super::sanitize_int_text("- 100", 11), "-100");
        assert_eq!(super::sanitize_int_text("--50", 11), "-50");
        assert_eq!(super::sanitize_int_text("10-20", 11), "1020");
        assert_eq!(super::sanitize_int_text("-", 11), "-");
        assert_eq!(super::sanitize_int_text("-12345", 4), "-123");
        let int_s = |s: &str| super::sanitize_int_text(s, 11);
        assert_eq!(super::sanitized_cursor_column("- 12", 3, &int_s), 2);
    }
}
