//! Semantic pills and tags. Every pill uses the same recipe as
//! `components::status_tag` — 14% tint background, 60% border, foreground
//! text — so contrast holds in both themes.
use crate::ui::views::rules::ActionKind;
use gpui_kit::component::{theme::ActiveTheme, StyledExt};
use gpui_kit::*;

/// Coarse color family resolved against the active theme at render time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tone {
    Success,
    Danger,
    Link,
    Chart,
    Warning,
    Muted,
}

fn action_tone(kind: ActionKind) -> Tone {
    match kind {
        ActionKind::Direct => Tone::Success,
        ActionKind::Block => Tone::Danger,
        ActionKind::Proxy => Tone::Link,
        ActionKind::DirectNic => Tone::Chart,
        ActionKind::Adaptive => Tone::Warning,
    }
}

fn tone_color(tone: Tone, cx: &App) -> Hsla {
    let theme = cx.theme();
    match tone {
        Tone::Success => theme.success,
        Tone::Danger => theme.danger,
        Tone::Link => theme.link,
        Tone::Chart => theme.chart_2,
        Tone::Warning => theme.warning,
        Tone::Muted => theme.muted_foreground,
    }
}

fn pill_box(tone: Tone, height: f32, cx: &App) -> Div {
    let accent = tone_color(tone, cx);
    div()
        .h(px(height))
        .px_2()
        .rounded_full()
        .border_1()
        .border_color(accent.opacity(0.6))
        .bg(accent.opacity(0.14))
        .flex()
        .items_center()
        .justify_center()
        .flex_shrink_0()
        .text_color(cx.theme().foreground)
}

/// Action capsule: kind picks the semantic color, text carries the detail.
pub fn action_pill(kind: ActionKind, text: impl Into<SharedString>, cx: &App) -> Div {
    pill_box(action_tone(kind), 20., cx)
        .text_xs()
        .font_medium()
        .min_w_0()
        .max_w_full()
        .overflow_hidden()
        .child(div().min_w_0().truncate().child(text.into()))
}

/// Semantic accent color for an action kind: dots, node rings and compact
/// text labels reuse the same tone mapping as `action_pill`.
pub fn action_accent(kind: ActionKind, cx: &App) -> Hsla {
    tone_color(action_tone(kind), cx)
}

/// 22px round position badge; digits shrink once the number needs three.
pub fn position_badge(position: usize, cx: &App) -> Div {
    let text = position.to_string();
    let badge = div()
        .w(px(22.))
        .h(px(22.))
        .rounded_full()
        .bg(cx.theme().muted)
        .flex()
        .items_center()
        .justify_center()
        .flex_shrink_0()
        .font_medium()
        .text_color(cx.theme().muted_foreground)
        .child(text.clone());
    if text.len() > 3 {
        badge.text_size(px(9.))
    } else {
        badge.text_xs()
    }
}

/// Tag moods for state markers like 「已停用」「命中」「选中」.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TagTone {
    Neutral,
    Warning,
    /// Reserved for destructive state markers; no caller yet.
    #[allow(dead_code)]
    Danger,
    Accent,
}

fn tag_tone(tone: TagTone) -> Tone {
    match tone {
        TagTone::Neutral => Tone::Muted,
        TagTone::Warning => Tone::Warning,
        TagTone::Danger => Tone::Danger,
        TagTone::Accent => Tone::Link,
    }
}

/// Small state capsule, visually lighter than `action_pill`.
pub fn tag_pill(text: impl Into<SharedString>, tone: TagTone, cx: &App) -> Div {
    pill_box(tag_tone(tone), 18., cx)
        .text_xs()
        .px_1p5()
        .child(text.into())
}

#[cfg(test)]
mod tests {
    use super::{action_tone, tag_tone, TagTone, Tone};
    use crate::ui::views::rules::ActionKind;

    #[test]
    fn action_tones_match_the_semantic_families() {
        assert_eq!(action_tone(ActionKind::Direct), Tone::Success);
        assert_eq!(action_tone(ActionKind::Block), Tone::Danger);
        assert_eq!(action_tone(ActionKind::Proxy), Tone::Link);
        assert_eq!(action_tone(ActionKind::DirectNic), Tone::Chart);
        assert_eq!(action_tone(ActionKind::Adaptive), Tone::Warning);
        assert_eq!(tag_tone(TagTone::Neutral), Tone::Muted);
        assert_eq!(tag_tone(TagTone::Warning), Tone::Warning);
        assert_eq!(tag_tone(TagTone::Danger), Tone::Danger);
        assert_eq!(tag_tone(TagTone::Accent), Tone::Link);
    }
}
