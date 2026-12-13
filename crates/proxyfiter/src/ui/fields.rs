//! Text entry shared by the listener, rule, probe and node editors.
use super::components::hint;
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    input::{Input, InputState},
    v_flex, Sizable,
};
use gpui_kit::*;

/// The entity lives for a whole edit, not one telemetry repaint.
pub(super) struct Field(Entity<InputState>);

impl Field {
    pub(super) fn new(
        value: impl Into<SharedString>,
        placeholder: &'static str,
        window: &mut Window,
        cx: &mut App,
    ) -> Self {
        Self(cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(value)
                .placeholder(placeholder)
        }))
    }

    pub(super) fn text(&self, cx: &App) -> String {
        self.0.read(cx).value().trim().to_owned()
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

    pub(super) fn render(&self, label: &'static str, cx: &App) -> Div {
        v_flex()
            .flex_1()
            .min_w_0()
            .gap_1()
            .child(hint(label, cx))
            .child(Input::new(&self.0).small().aria_label(label))
    }
}

/// The selected option has a filled background in both color schemes.
pub(super) fn choice(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    active: bool,
) -> Button {
    let button = Button::new(id).small().label(label);
    if active {
        button.primary()
    } else {
        button.outline()
    }
}

pub(super) fn port(value: &str) -> anyhow::Result<u16> {
    value
        .parse::<u16>()
        .ok()
        .filter(|p| *p > 0)
        .ok_or_else(|| anyhow::anyhow!("端口必须是 1 至 65535 的整数"))
}

/// Avoid reusing a deleted node ID: its traffic may still be in the ledger.
pub(super) fn fresh_id(prefix: &str) -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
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
            assert!(port(invalid).is_err());
        }
        assert_eq!(port("65535").unwrap(), 65535);
    }
}
