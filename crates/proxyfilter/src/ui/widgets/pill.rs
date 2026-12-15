//! Semantic pills and tags. Every pill uses the same recipe as
//! `components::status_tag` — 14% tint background, 60% border, foreground
//! text — so contrast holds in both themes.
use crate::ui::palette;
use crate::ui::tokens::BADGE_TEXT;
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

/// Single global semantic badge shared across Rules, Connections, Proxies,
/// Engines, Overview, Protection and Settings so every status/protocol/action
/// capsule has identical 19px height, 4px radius, 11px typography and contrast.
pub fn semantic_badge(text: impl Into<SharedString>, accent: Hsla, cx: &App) -> Div {
    let dark = cx.theme().is_dark();
    div()
        .h(px(19.))
        .px_1p5()
        .rounded(px(4.))
        .border_1()
        .border_color(accent.opacity(0.42))
        .bg(palette::status_tint(accent, dark))
        .flex()
        .items_center()
        .justify_center()
        .flex_shrink_0()
        .text_size(BADGE_TEXT)
        .font_medium()
        .text_color(cx.theme().foreground)
        .child(div().min_w_0().truncate().child(text.into()))
}

fn pill_box(tone: Tone, height: f32, cx: &App) -> Div {
    let accent = tone_color(tone, cx);
    let dark = cx.theme().is_dark();
    div()
        .h(px(height))
        .px_1p5()
        .rounded(px(4.))
        .border_1()
        .border_color(accent.opacity(0.42))
        .bg(palette::status_tint(accent, dark))
        .flex()
        .items_center()
        .justify_center()
        .flex_shrink_0()
        .text_color(cx.theme().foreground)
}

/// Action capsule: kind picks the semantic color, text carries the detail.
pub fn action_pill(kind: ActionKind, text: impl Into<SharedString>, cx: &App) -> Div {
    pill_box(action_tone(kind), 19., cx)
        .text_size(BADGE_TEXT)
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

/// 20px round position badge; digits shrink once the number needs three.
pub fn position_badge(position: usize, cx: &App) -> Div {
    let text = position.to_string();
    let badge = div()
        .w(px(20.))
        .h(px(20.))
        .rounded(px(4.))
        .bg(cx.theme().muted.opacity(0.7))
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
        badge.text_size(BADGE_TEXT)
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
    pill_box(tag_tone(tone), 19., cx)
        .text_size(BADGE_TEXT)
        .font_medium()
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
