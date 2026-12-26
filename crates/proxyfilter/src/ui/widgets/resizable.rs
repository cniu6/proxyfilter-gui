//! Dialogs the user can size. A dialog opens at a size that follows the
//! window, can be dragged by any edge or corner while it stays centred, keeps
//! the size the user chose, and goes back to the automatic one on a double
//! click.
use crate::i18n::desk;
use crate::ui::ProxyFilterApp;
use gpui_kit::base::ElementExt;
use gpui_kit::component::{dialog::Dialog, theme::ActiveTheme, tooltip::Tooltip};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

/// Space always left between a dialog and the window's edge.
const MARGIN: f32 = 24.;
/// How far into the dialog an edge can be grabbed.
const GRIP: f32 = 5.;
const CORNER: f32 = 14.;

/// How one dialog is sized.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Spec {
    /// Name in the preferences file.
    pub key: &'static str,
    /// The smallest size it opens at on a large enough window.
    pub width: f32,
    /// `None` lets the content decide the height until the user drags it.
    pub height: Option<f32>,
    /// Share of the window it takes once that is more than the base size.
    pub share: (f32, f32),
    /// The largest it opens at by itself; dragging can go on to the window.
    pub most: (f32, f32),
    /// The smallest it can be dragged to.
    pub least: (f32, f32),
}

impl Spec {
    /// A short question or form: its height follows its text.
    pub(crate) const fn small(key: &'static str, width: f32) -> Self {
        Self {
            key,
            width,
            height: None,
            share: (0.3, 0.),
            most: (width * 1.3, 0.),
            least: (320., 160.),
        }
    }

    /// The width and, where it is set, the height in a window of `view`.
    pub(crate) fn size(&self, saved: Option<(u16, u16)>, view: (f32, f32)) -> (f32, Option<f32>) {
        let view = (
            if view.0.is_finite() {
                view.0.max(0.)
            } else {
                self.width + MARGIN
            },
            if view.1.is_finite() {
                view.1.max(0.)
            } else {
                self.height.unwrap_or(self.least.1) + MARGIN
            },
        );
        let room = |side: f32| (side - MARGIN).max(0.);
        if let Some((width, height)) = saved {
            let height = (height > 0).then(|| f32::from(height).min(room(view.1)));
            return (f32::from(width).min(room(view.0)), height);
        }
        let width = (view.0 * self.share.0)
            .min(self.most.0)
            .max(self.width)
            .min(room(view.0));
        let height = self.height.map(|base| {
            (view.1 * self.share.1)
                .min(self.most.1)
                .max(base)
                .min(room(view.1))
        });
        (width.floor(), height.map(f32::floor))
    }
}

/// An edge or corner of a dialog under the pointer.
#[derive(Clone, Copy, Debug)]
pub(crate) struct DialogDrag {
    pub key: &'static str,
    /// Which way each side grows as the pointer moves: -1, 0 or 1.
    pub toward: (f32, f32),
    grab: Point<Pixels>,
    size: (f32, f32),
    /// The height the content chose, kept while only the width is dragged.
    auto_height: bool,
    least: (f32, f32),
}

impl DialogDrag {
    /// The size with the pointer at `at`; a height of 0 means the content
    /// still decides. The dialog is centred, so a side moves at half the rate
    /// the size changes.
    pub(crate) fn size_at(&self, at: Point<Pixels>, view: (f32, f32)) -> (u16, u16) {
        let along = |start: f32, toward: f32, moved: Pixels, least: f32, view: f32| {
            let least = if least.is_finite() { least.max(1.) } else { 1. };
            let start = if start.is_finite() {
                start.max(least)
            } else {
                least
            };
            let most = if view.is_finite() {
                (view - MARGIN).max(least)
            } else {
                f32::from(u16::MAX)
            };
            let delta = 2. * toward * f32::from(moved);
            let raw = if delta.is_finite() {
                start + delta
            } else {
                start
            };
            let clamped = if raw.is_finite() {
                raw.clamp(least, most)
            } else {
                start.clamp(least, most)
            };
            clamped.round() as u16
        };
        let width = along(
            self.size.0,
            self.toward.0,
            at.x - self.grab.x,
            self.least.0,
            view.0,
        );
        let height = if self.auto_height && self.toward.1 == 0. {
            0
        } else {
            along(
                self.size.1,
                self.toward.1,
                at.y - self.grab.y,
                self.least.1.min(self.size.1),
                view.1,
            )
        };
        (width, height)
    }

    pub(crate) fn cursor(&self) -> CursorStyle {
        cursor(self.toward)
    }
}

fn cursor(toward: (f32, f32)) -> CursorStyle {
    if toward.1 == 0. {
        CursorStyle::ResizeLeftRight
    } else if toward.0 == 0. {
        CursorStyle::ResizeUpDown
    } else if toward.0 == toward.1 {
        CursorStyle::ResizeUpLeftDownRight
    } else {
        CursorStyle::ResizeUpRightDownLeft
    }
}

/// `card` sized by `spec` and the user, with edges to drag. The card must let
/// its body scroll or stretch, since it can be made smaller than its content.
pub(crate) fn dialog(
    app: &ProxyFilterApp,
    spec: Spec,
    card: Stateful<Div>,
    cx: &Context<ProxyFilterApp>,
) -> Stateful<Div> {
    let (width, height) = app.desk.dialog_size(&spec);
    let bounds = app.desk.dialog_bounds.clone();
    let dragging = app.desk.dialog_drag.is_some_and(|d| d.key == spec.key);
    card.relative()
        .w(px(width))
        .max_w_full()
        .when_some(height, |card, height| card.h(px(height)).max_h_full())
        .on_prepaint(move |drawn, _, _| {
            bounds.borrow_mut().insert(spec.key, drawn.size);
        })
        .children(
            [
                (-1., 0.),
                (1., 0.),
                (0., -1.),
                (0., 1.),
                (-1., -1.),
                (1., -1.),
                (-1., 1.),
                (1., 1.),
            ]
            .map(|toward| grip(spec, toward, dragging, cx)),
        )
}

/// Size one of the component library's message dialogs, which lay themselves
/// out: its width can be dragged by a grip in the corner of its footer, and its
/// height follows the text.
pub(crate) fn message(
    dialog: Dialog,
    spec: Spec,
    app: &WeakEntity<ProxyFilterApp>,
    footer: impl IntoElement,
    cx: &App,
) -> Dialog {
    let width = app
        .read_with(cx, |app, _| app.desk.dialog_size(&spec).0)
        .unwrap_or(spec.width);
    let mark = cx.theme().muted_foreground.opacity(0.55);
    let app = app.clone();
    let grip = div()
        .id(SharedString::from(format!("{}-grip", spec.key)))
        .absolute()
        .right(px(-14.))
        .bottom(px(-14.))
        .size(px(CORNER))
        .flex()
        .items_end()
        .justify_end()
        .p(px(3.))
        .cursor(CursorStyle::ResizeLeftRight)
        .child(
            div()
                .size(px(6.))
                .border_r_2()
                .border_b_2()
                .border_color(mark),
        )
        .tooltip(|window, cx| Tooltip::new(desk::resize_tip()).build(window, cx))
        .on_mouse_down(MouseButton::Left, move |event, _, cx| {
            cx.stop_propagation();
            let _ = app.update(cx, |app, cx| {
                if event.click_count >= 2 {
                    app.desk.dialog_drag = None;
                    app.desk.dialogs.remove(spec.key);
                    app.save_ui_prefs();
                } else {
                    app.desk.dialog_drag = Some(DialogDrag {
                        key: spec.key,
                        toward: (1., 0.),
                        grab: event.position,
                        size: (width, 0.),
                        auto_height: true,
                        least: spec.least,
                    });
                }
                cx.notify();
            });
        });
    dialog
        .w(px(width))
        .footer(div().relative().w_full().child(footer).child(grip))
}

fn grip(
    spec: Spec,
    toward: (f32, f32),
    dragging: bool,
    cx: &Context<ProxyFilterApp>,
) -> Stateful<Div> {
    let (x, y) = toward;
    let corner = x != 0. && y != 0.;
    let mark = cx.theme().muted_foreground.opacity(0.55);
    let id = SharedString::from(format!("{}-grip-{x}-{y}", spec.key));
    div()
        .id(id)
        .absolute()
        .map(|grip| match (x < 0., x > 0.) {
            (true, _) => grip.left_0(),
            (_, true) => grip.right_0(),
            _ => grip.left(px(CORNER)).right(px(CORNER)),
        })
        .map(|grip| match (y < 0., y > 0.) {
            (true, _) => grip.top_0(),
            (_, true) => grip.bottom_0(),
            _ => grip.top(px(CORNER)).bottom(px(CORNER)),
        })
        .when(corner, |grip| grip.size(px(CORNER)))
        .when(!corner && y == 0., |grip| grip.w(px(GRIP)))
        .when(!corner && x == 0., |grip| grip.h(px(GRIP)))
        .cursor(cursor(toward))
        // While one edge moves, the others must not take the pointer.
        .when(!dragging, |grip| grip.occlude())
        // The bottom-right corner shows that the dialog can be sized.
        .when(x > 0. && y > 0., |grip| {
            grip.flex()
                .items_end()
                .justify_end()
                .p(px(3.))
                .child(
                    div()
                        .size(px(6.))
                        .border_r_2()
                        .border_b_2()
                        .border_color(mark),
                )
                .tooltip(|window, cx| Tooltip::new(desk::resize_tip()).build(window, cx))
        })
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |app, event: &MouseDownEvent, _, cx| {
                cx.stop_propagation();
                if event.click_count >= 2 {
                    app.desk.dialog_drag = None;
                    app.desk.dialogs.remove(spec.key);
                    app.save_ui_prefs();
                } else {
                    app.desk.dialog_drag = grab(app, spec, toward, event.position);
                }
                cx.notify();
            }),
        )
}

fn grab(
    app: &ProxyFilterApp,
    spec: Spec,
    toward: (f32, f32),
    at: Point<Pixels>,
) -> Option<DialogDrag> {
    let size = *app.desk.dialog_bounds.borrow().get(spec.key)?;
    let (_, height) = app.desk.dialog_size(&spec);
    Some(DialogDrag {
        key: spec.key,
        toward,
        grab: at,
        size: (f32::from(size.width), f32::from(size.height)),
        auto_height: height.is_none(),
        least: spec.least,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    const BIG: Spec = Spec {
        key: "t",
        width: 1000.,
        height: Some(680.),
        share: (0.8, 0.85),
        most: (1600., 1000.),
        least: (480., 320.),
    };

    #[test]
    fn a_dialog_opens_larger_in_a_larger_window_and_fits_a_small_one() {
        assert_eq!(BIG.size(None, (1100., 700.)), (1000., Some(676.)));
        assert_eq!(BIG.size(None, (1800., 1000.)), (1440., Some(850.)));
        assert_eq!(BIG.size(None, (3000., 2000.)), (1600., Some(1000.)));
        assert_eq!(BIG.size(None, (760., 540.)), (736., Some(516.)));
        let small = Spec::small("s", 440.);
        assert_eq!(small.size(None, (1280., 800.)), (440., None));
        assert_eq!(small.size(None, (3000., 2000.)), (572., None));
    }

    #[test]
    fn a_chosen_size_is_kept_but_never_leaves_the_window() {
        assert_eq!(
            BIG.size(Some((600, 500)), (1800., 1000.)),
            (600., Some(500.))
        );
        assert_eq!(BIG.size(Some((1700, 0)), (1000., 700.)), (976., None));
    }

    #[test]
    fn a_dragged_side_follows_the_pointer_from_the_centre() {
        let drag = DialogDrag {
            key: "t",
            toward: (1., 0.),
            grab: point(px(500.), px(300.)),
            size: (600., 240.),
            auto_height: true,
            least: (320., 160.),
        };
        let view = (1280., 800.);
        assert_eq!(drag.size_at(point(px(550.), px(900.)), view), (700, 0));
        assert_eq!(drag.size_at(point(px(0.), px(300.)), view), (320, 0));
        let corner = DialogDrag {
            toward: (-1., 1.),
            ..drag
        };
        assert_eq!(corner.size_at(point(px(450.), px(400.)), view), (700, 440));
        assert_eq!(
            corner.size_at(point(px(-900.), px(2000.)), view),
            (1256, 776)
        );
    }

    #[test]
    fn non_finite_pointer_or_viewport_never_collapses_dialog_to_zero() {
        let drag = DialogDrag {
            key: "t",
            toward: (1., 1.),
            grab: point(px(500.), px(300.)),
            size: (600., 400.),
            auto_height: false,
            least: (320., 160.),
        };
        assert_eq!(
            drag.size_at(point(px(f32::NAN), px(f32::NAN)), (1280., 800.)),
            (600, 400)
        );
        assert_eq!(
            drag.size_at(point(px(520.), px(310.)), (f32::NAN, f32::NAN)),
            (640, 420)
        );
        let (w, h) = BIG.size(None, (f32::NAN, f32::NAN));
        assert!(w >= BIG.least.0 && w.is_finite());
        assert!(h.is_some_and(|h| h >= BIG.least.1 && h.is_finite()));
    }
}
