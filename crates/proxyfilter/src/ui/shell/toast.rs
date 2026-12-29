//! Floating top-center auto-dismiss message toasts in ProxyFilterGUI's native
//! frosted Fluent surface style. Hovers above page content and modals with zero
//! layout jump and zero idle timers when no messages are visible. A message
//! under the pointer stays; warnings and errors can be copied.
use crate::i18n::{common, logs as copy_tr};
use crate::ui::{palette, tokens, ProxyFilterApp};
use gpui_kit::base::animation::cubic_bezier;
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex,
    theme::ActiveTheme,
    v_flex, Icon, IconName, Sizable, StyledExt,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfilter_core::redact_secrets;
use web_time::{Duration, Instant};

/// How long a message under the pointer may stay.
const HELD_DURATION: Duration = Duration::from_secs(600);
const INFO_DURATION: Duration = Duration::from_millis(3200);
const ERROR_DURATION: Duration = Duration::from_millis(5200);
const EXIT_DURATION: Duration = Duration::from_millis(200);
const ENTER_DURATION: Duration = Duration::from_millis(200);
const TICK_INTERVAL: Duration = Duration::from_millis(120);
const MAX_VISIBLE_TOASTS: usize = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::ui) enum ToastKind {
    Info,
    Success,
    Warning,
    Error,
}

impl ToastKind {
    fn default_duration(self) -> Duration {
        match self {
            Self::Info | Self::Success => INFO_DURATION,
            Self::Warning | Self::Error => ERROR_DURATION,
        }
    }

    fn visual(self, cx: &App) -> (IconName, Hsla) {
        let theme = cx.theme();
        match self {
            Self::Info => (IconName::Info, theme.info),
            Self::Success => (IconName::CircleCheck, theme.success),
            Self::Warning => (IconName::TriangleAlert, theme.warning),
            Self::Error => (IconName::CircleX, theme.danger),
        }
    }
}

#[derive(Debug, Clone)]
pub(in crate::ui) struct ToastItem {
    pub id: u64,
    pub kind: ToastKind,
    pub text: SharedString,
    pub created: Instant,
    pub duration: Duration,
    pub closing_at: Option<Instant>,
}

/// Push a toast into `queue`, deduplicating identical live messages and capping length.
pub(in crate::ui) fn push_into(
    queue: &mut Vec<ToastItem>,
    seq: &mut u64,
    kind: ToastKind,
    text: impl Into<SharedString>,
    now: Instant,
) {
    let text: SharedString = text.into();
    if text.trim().is_empty() {
        return;
    }
    if let Some(existing) = queue
        .iter_mut()
        .rev()
        .find(|item| item.closing_at.is_none() && item.kind == kind && item.text == text)
    {
        existing.created = now;
        existing.duration = kind.default_duration();
        return;
    }
    *seq = seq.wrapping_add(1).max(1);
    queue.push(ToastItem {
        id: *seq,
        kind,
        text,
        created: now,
        duration: kind.default_duration(),
        closing_at: None,
    });
    while queue.len() > MAX_VISIBLE_TOASTS {
        queue.remove(0);
    }
}

/// Keep a message while the pointer is on it; its time starts again after.
fn hold(item: &mut ToastItem, held: bool, now: Instant) {
    if item.closing_at.is_some() {
        return;
    }
    item.created = now;
    item.duration = if held {
        HELD_DURATION
    } else {
        item.kind.default_duration()
    };
}

/// Advance toast lifecycles: transition expired items into exit animation and
/// drop items whose exit animation has finished.
pub(in crate::ui) fn reap(queue: &mut Vec<ToastItem>, now: Instant, animate: bool) -> bool {
    let mut changed = false;
    for item in queue.iter_mut() {
        if item.closing_at.is_none() && now.saturating_duration_since(item.created) >= item.duration
        {
            item.closing_at = Some(now);
            changed = true;
        }
    }
    let before = queue.len();
    queue.retain(|item| match item.closing_at {
        None => true,
        Some(started) if animate => now.saturating_duration_since(started) < EXIT_DURATION,
        Some(_) => false,
    });
    if queue.len() != before {
        changed = true;
    }
    changed
}

impl ProxyFilterApp {
    pub(in crate::ui) fn push_toast(&mut self, kind: ToastKind, text: impl Into<SharedString>) {
        push_into(
            &mut self.toasts,
            &mut self.toast_seq,
            kind,
            text,
            Instant::now(),
        );
    }

    pub(in crate::ui) fn hold_toast(&mut self, id: u64, held: bool) {
        if let Some(item) = self.toasts.iter_mut().find(|t| t.id == id) {
            hold(item, held, Instant::now());
        }
    }

    /// Put a message or log text on the clipboard, with passwords masked.
    pub(in crate::ui) fn copy_redacted(&mut self, text: &str, cx: &mut Context<Self>) {
        let text = redact_secrets(text, &self.core.config.read());
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.message(copy_tr::text_copied());
        cx.notify();
    }

    pub(in crate::ui) fn dismiss_toast(&mut self, id: u64) {
        let animate = self.animations;
        let now = Instant::now();
        if animate {
            if let Some(item) = self.toasts.iter_mut().find(|t| t.id == id) {
                if item.closing_at.is_none() {
                    item.closing_at = Some(now);
                }
            }
        } else {
            self.toasts.retain(|t| t.id != id);
        }
    }

    /// Reap expired toasts and start the lightweight self-stopping clock while
    /// at least one toast is mounted.
    pub(super) fn tick_toasts(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let animate = crate::ui::animations_enabled() && !cx.reduce_motion();
        reap(&mut self.toasts, Instant::now(), animate);
        if self.toasts.is_empty() || self.toast_clock_running {
            return;
        }
        self.toast_clock_running = true;
        cx.spawn(async move |weak, cx| loop {
            cx.background_executor().timer(TICK_INTERVAL).await;
            let keep_going = weak.update(cx, |app, cx| {
                let animate = crate::ui::animations_enabled() && !cx.reduce_motion();
                let changed = reap(&mut app.toasts, Instant::now(), animate);
                if changed {
                    cx.notify();
                }
                let alive = !app.toasts.is_empty();
                if !alive {
                    app.toast_clock_running = false;
                }
                alive
            });
            if !matches!(keep_going, Ok(true)) {
                break;
            }
        })
        .detach();
    }
}

/// Top-center floating toast stack rendered over content and modals.
/// Transparent space around the pills never blocks clicks underneath.
pub(super) fn layer(app: &ProxyFilterApp, cx: &Context<ProxyFilterApp>) -> Option<Div> {
    if app.toasts.is_empty() {
        return None;
    }
    let animate = crate::ui::animations_enabled() && !cx.reduce_motion();
    let theme = cx.theme().clone();
    let dark = theme.is_dark();

    let pills = app.toasts.iter().map(|item| {
        let id = item.id;
        let closing = item.closing_at.is_some();
        let (icon_name, accent) = item.kind.visual(cx);
        let border = accent.opacity(if dark { 0.44 } else { 0.36 });
        let icon_bg = palette::status_tint(accent, dark);
        let sheen = palette::card_top_sheen(cx);
        let copyable = matches!(item.kind, ToastKind::Error | ToastKind::Warning);
        let text = item.text.clone();

        let pill = h_flex()
            .id(("toast-pill", id))
            .role(
                if matches!(item.kind, ToastKind::Error | ToastKind::Warning) {
                    Role::Alert
                } else {
                    Role::Status
                },
            )
            .aria_label(item.text.clone())
            .occlude()
            .relative()
            .overflow_hidden()
            .items_center()
            .gap_2p5()
            .max_w_full()
            .min_w_0()
            .pl_3()
            .pr_2()
            .py_2()
            .rounded(tokens::CARD_RADIUS)
            .bg(theme.popover)
            .border_1()
            .border_color(border)
            .shadow_lg()
            .cursor_pointer()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_hover(cx.listener(move |this, hovered: &bool, _, _| {
                this.hold_toast(id, *hovered);
            }))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.dismiss_toast(id);
                cx.notify();
            }))
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .h(px(1.))
                    .bg(sheen),
            )
            .child(
                div()
                    .w(px(22.))
                    .h(px(22.))
                    .rounded_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .flex_shrink_0()
                    .bg(icon_bg)
                    .child(Icon::new(icon_name).with_size(px(13.)).text_color(accent)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(tokens::BODY)
                    .font_medium()
                    .text_color(theme.foreground)
                    .child(item.text.clone()),
            )
            .when(copyable, |pill| {
                pill.child(
                    Button::new(("toast-copy", id))
                        .ghost()
                        .xsmall()
                        .tab_stop(false)
                        .icon(IconName::Copy)
                        .tooltip(copy_tr::copy_text())
                        .accessibility_label(copy_tr::copy_text())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.copy_redacted(&text, cx);
                        })),
                )
            })
            .child(
                Button::new(("toast-close", id))
                    .ghost()
                    .xsmall()
                    .tab_stop(false)
                    .icon(IconName::Close)
                    .accessibility_label(common::close())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.dismiss_toast(id);
                        cx.notify();
                    })),
            );

        if animate {
            let phase_key = (id << 1) | u64::from(closing);
            pill.with_animation(
                ElementId::NamedInteger("toast-motion".into(), phase_key),
                Animation::new(if closing {
                    EXIT_DURATION
                } else {
                    ENTER_DURATION
                })
                .with_easing(cubic_bezier(0.16, 1., 0.3, 1.)),
                move |el, delta| {
                    if closing {
                        el.opacity(1. - delta).mt(px(-8. * delta))
                    } else {
                        el.opacity(delta).mt(px(-10. * (1. - delta)))
                    }
                },
            )
            .into_any_element()
        } else {
            pill.into_any_element()
        }
    });

    Some(
        div()
            .absolute()
            .top(tokens::TITLEBAR_HEIGHT + px(4.))
            .left_0()
            .right_0()
            .px_4()
            .flex()
            .justify_center()
            .child(
                v_flex()
                    .max_w(px(540.))
                    .min_w_0()
                    .items_center()
                    .gap_2()
                    .children(pills),
            ),
    )
}

#[cfg(test)]
mod tests {
    use super::{hold, push_into, reap, ToastKind};
    use super::{EXIT_DURATION, INFO_DURATION, MAX_VISIBLE_TOASTS};
    use web_time::{Duration, Instant};

    #[test]
    fn a_message_under_the_pointer_stays() {
        let mut queue = Vec::new();
        let t0 = Instant::now();
        push_into(&mut queue, &mut 0, ToastKind::Info, "Saved", t0);
        hold(&mut queue[0], true, t0);
        let left = t0 + INFO_DURATION * 3;
        assert!(!reap(&mut queue, left, false));
        hold(&mut queue[0], false, left);
        assert!(reap(&mut queue, left + INFO_DURATION, false));
        assert!(queue.is_empty());
    }

    #[test]
    fn toasts_deduplicate_cap_stack_and_expire_cleanly() {
        let mut queue = Vec::new();
        let mut seq = 0;
        let t0 = Instant::now();

        push_into(&mut queue, &mut seq, ToastKind::Info, "   ", t0);
        assert!(queue.is_empty());

        push_into(&mut queue, &mut seq, ToastKind::Info, "Saved", t0);
        push_into(
            &mut queue,
            &mut seq,
            ToastKind::Info,
            "Saved",
            t0 + Duration::from_secs(1),
        );
        assert_eq!(queue.len(), 1);
        assert_eq!(queue[0].created, t0 + Duration::from_secs(1));

        for i in 0..6 {
            push_into(
                &mut queue,
                &mut seq,
                ToastKind::Success,
                format!("msg-{i}"),
                t0 + Duration::from_secs(1),
            );
        }
        assert_eq!(queue.len(), MAX_VISIBLE_TOASTS);

        // Before expiry nothing closes.
        assert!(!reap(&mut queue, t0 + Duration::from_secs(3), true));
        assert_eq!(queue.len(), MAX_VISIBLE_TOASTS);

        // Past INFO_DURATION items enter closing phase, then disappear after EXIT_DURATION.
        let expire_at = t0 + Duration::from_secs(1) + INFO_DURATION;
        assert!(reap(&mut queue, expire_at, true));
        assert!(queue.iter().all(|t| t.closing_at.is_some()));
        assert!(reap(&mut queue, expire_at + EXIT_DURATION, true));
        assert!(queue.is_empty());
    }
}
