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
        let initial: SharedString = value.into();
        let cleaned = sanitize_port_text(&initial);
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
                    let cleaned = sanitize_port_text(&raw);
                    if cleaned != raw.as_ref() {
                        input.set_value(cleaned, window, cx);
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

fn sanitize_port_text(raw: &str) -> String {
    raw.chars().filter(|c| c.is_ascii_digit()).take(5).collect()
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
}
