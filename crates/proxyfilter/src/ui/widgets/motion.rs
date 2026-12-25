//! Movement for switching between tabs and sections.
//!
//! The "page and control animations" setting decides, as it does for the
//! sidebar and the page transition. Remote desktops and machines with system
//! effects turned off used to lose these transitions while the switch in the
//! settings still read on.
use crate::ui::tokens;
use gpui_kit::base::animation::cubic_bezier;
use gpui_kit::base::motion::{transition_with_status, MotionStatus, Transition};
use gpui_kit::*;
use std::time::Duration;

/// How far new content rises while it fades in.
const RISE: f32 = 8.;

/// Whether switching between choices should move.
pub(crate) fn switching(cx: &App) -> bool {
    crate::ui::animations_switched_on() && !cx.reduce_motion()
}

/// The shared timing of a switch: the sidebar marker's curve and length.
pub(crate) fn policy(cx: &App) -> Transition {
    over(tokens::nav_slide_ms(), cx)
}

fn over(millis: u64, cx: &App) -> Transition {
    Transition::new(Duration::from_millis(if switching(cx) {
        millis
    } else {
        0
    }))
    .ease(cubic_bezier(0.33, 0., 0.1, 1.))
}

/// Content that fades and rises into place whenever `key` changes. The first
/// showing is still, as the page around it has its own transition.
///
/// Built on value transitions rather than a timed effect, which can stay on
/// its first frame on plain X11.
#[derive(IntoElement)]
pub(crate) struct Enter {
    id: &'static str,
    key: u64,
    content: Div,
}

pub(crate) fn enter(id: &'static str, key: u64, content: Div) -> Enter {
    Enter { id, key, content }
}

/// How far `id` has arrived since it first showed up, from 0 to 1: dialogs,
/// pages and editors fade in with it. An id not drawn for a frame starts over.
pub(crate) fn shown(
    id: impl Into<SharedString>,
    millis: u64,
    window: &mut Window,
    cx: &mut App,
) -> f32 {
    let id: SharedString = id.into();
    // The first frame holds the start; the next one sets the target.
    let mounted = window.use_keyed_state(id.clone(), cx, |_, _| false);
    let target = if *mounted.read(cx) { 1. } else { 0. };
    if target == 0. {
        if !switching(cx) {
            return 1.;
        }
        mounted.update(cx, |mounted, cx| {
            *mounted = true;
            cx.notify();
        });
        window.request_animation_frame();
    }
    let motion = transition_with_status(id, target, over(millis, cx), window, cx);
    if matches!(motion.status, MotionStatus::Delayed | MotionStatus::Running) {
        window.request_animation_frame();
    }
    motion.value.clamp(0., 1.)
}

/// A dimmed backdrop arriving: the layer stays put and only the card centred
/// in it moves.
pub(crate) fn rise_in_backdrop<E: Styled>(backdrop: E, shown: f32) -> E {
    if shown >= 1. {
        return backdrop;
    }
    backdrop.pt(px((1. - shown) * RISE * 2.)).opacity(shown)
}

/// How much of the new content shows while the counter runs up to `target`.
fn progress(target: f32, value: f32) -> f32 {
    1. - (target - value).clamp(0., 1.)
}

impl RenderOnce for Enter {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let key = self.key;
        // The key last drawn, and how many times it has changed.
        let seen = window.use_keyed_state((self.id, 0usize), cx, |_, _| (key, 0u32));
        let (last, mut turn) = *seen.read(cx);
        if last != key {
            turn = turn.wrapping_add(1);
            seen.update(cx, |seen, _| *seen = (key, turn));
        }
        let target = turn as f32;
        let policy = policy(cx);
        let motion = transition_with_status(
            SharedString::from(format!("{}-turn", self.id)),
            target,
            policy,
            window,
            cx,
        );
        if matches!(motion.status, MotionStatus::Delayed | MotionStatus::Running) {
            window.request_animation_frame();
        }
        let shown = progress(target, motion.value);
        self.content
            .relative()
            .top(px((1. - shown) * RISE))
            .opacity(shown)
    }
}

#[cfg(test)]
mod tests {
    use super::progress;

    #[test]
    fn new_content_runs_from_hidden_to_shown() {
        assert_eq!(progress(0., 0.), 1.);
        assert_eq!(progress(1., 0.), 0.);
        assert_eq!(progress(1., 0.25), 0.25);
        assert_eq!(progress(1., 1.), 1.);
        // Switching again before the last one finished starts over.
        assert_eq!(progress(2., 0.5), 0.);
    }
}
