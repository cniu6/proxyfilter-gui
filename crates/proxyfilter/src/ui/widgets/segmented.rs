//! Universal Fluent sliding segmented control shared across every mode switch,
//! view style switcher, tab bar, theme selector, and filter strip in the app.
//!
//! Uses `gpui_kit::base::motion::transition_with_status` + `on_prepaint` bounds
//! tracking — the exact same motion engine and cubic-bezier curve as the sidebar
//! navigation rail — so switching any option smoothly glides both the raised
//! selection thumb and the bottom primary accent pill to the active item.
use crate::ui::tokens::{self, ROW_RADIUS};
use crate::ui::{palette, ProxyFilterApp};
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::base::animation::cubic_bezier;
use gpui_kit::base::motion::{transition_with_status, MotionStatus, Transition};
use gpui_kit::base::ElementExt;
use gpui_kit::component::{h_flex, theme::ActiveTheme, tooltip::Tooltip, Icon, Sizable, StyledExt};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

#[derive(Default)]
struct SegBounds {
    origin_x: Pixels,
    origin_y: Pixels,
    items: Vec<Bounds<Pixels>>,
}

impl SegBounds {
    fn set(&mut self, index: usize, bounds: Bounds<Pixels>) {
        if self.items.len() <= index {
            self.items.resize(index + 1, Bounds::default());
        }
        self.items[index] = bounds;
    }

    fn relative_rect(&self, index: usize) -> Option<(f32, f32, f32, f32)> {
        let item = *self.items.get(index)?;
        let w = f32::from(item.size.width);
        let h = f32::from(item.size.height);
        if w <= 0. || h <= 0. {
            return None;
        }
        Some((
            f32::from(item.left() - self.origin_x),
            f32::from(item.top() - self.origin_y),
            w,
            h,
        ))
    }
}

enum SegContent {
    Label(SharedString),
    Icon(AssetIcon),
}

type SelectHandler = Rc<dyn Fn(&mut Window, &mut App)>;

struct SegItem {
    content: SegContent,
    tooltip: SharedString,
    on_select: SelectHandler,
}

#[derive(IntoElement)]
struct SlidingSegmented {
    id: SharedString,
    compact: bool,
    wrap: bool,
    selected: Option<usize>,
    items: Vec<SegItem>,
}

impl SlidingSegmented {
    fn accent_bar_width(thumb_w: f32) -> f32 {
        (thumb_w * 0.48).clamp(12., 26.)
    }
}

impl RenderOnce for SlidingSegmented {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let bounds_state = window.use_keyed_state(
            ElementId::Name(format!("seg-bounds-{}", self.id).into()),
            cx,
            |_, _| Rc::new(RefCell::new(SegBounds::default())),
        );
        let bounds_ref = bounds_state.read(cx).clone();
        let target = self
            .selected
            .and_then(|idx| bounds_ref.borrow().relative_rect(idx));

        let animated_rect = if let Some((tx, ty, tw, th)) = target {
            let animate = crate::ui::animations_enabled() && !cx.reduce_motion();
            let policy = Transition::new(Duration::from_millis(if animate {
                tokens::nav_slide_ms()
            } else {
                0
            }))
            .ease(cubic_bezier(0.33, 0., 0.1, 1.));
            let mx = transition_with_status(
                ElementId::Name(format!("seg-x-{}", self.id).into()),
                tx,
                policy.clone(),
                window,
                cx,
            );
            let my = transition_with_status(
                ElementId::Name(format!("seg-y-{}", self.id).into()),
                ty,
                policy.clone(),
                window,
                cx,
            );
            let mw = transition_with_status(
                ElementId::Name(format!("seg-w-{}", self.id).into()),
                tw,
                policy.clone(),
                window,
                cx,
            );
            let mh = transition_with_status(
                ElementId::Name(format!("seg-h-{}", self.id).into()),
                th,
                policy,
                window,
                cx,
            );
            if [mx.status, my.status, mw.status, mh.status]
                .into_iter()
                .any(|s| matches!(s, MotionStatus::Delayed | MotionStatus::Running))
            {
                window.request_animation_frame();
            }
            Some((mx.value, my.value, mw.value, mh.value))
        } else {
            if self.selected.is_some() {
                window.request_animation_frame();
            }
            None
        };

        let inner_radius = px((f32::from(ROW_RADIUS) - 1.5).max(3.));
        let item_h = if self.compact { px(24.) } else { px(26.) };
        let checked_bg = palette::checked(cx);
        let hover_bg = theme.secondary_hover.opacity(0.65);
        let primary = theme.primary;
        let fg = theme.foreground;
        let muted_fg = theme.muted_foreground;
        let use_fallback = animated_rect.is_none();

        let track_bounds = bounds_ref.clone();
        let mut options_row = h_flex()
            .relative()
            .items_center()
            .gap_0p5()
            .when(self.wrap, |row| row.flex_wrap());

        for (index, item) in self.items.into_iter().enumerate() {
            let active = self.selected == Some(index);
            let item_bounds = bounds_ref.clone();
            let tip = item.tooltip;
            let on_select = item.on_select;

            let mut btn = h_flex()
                .id((self.id.clone(), index))
                .relative()
                .h(item_h)
                .items_center()
                .justify_center()
                .rounded(inner_radius)
                .cursor_pointer()
                .when(active && use_fallback, |el| el.bg(checked_bg))
                .when(!active, |el| {
                    el.hover(move |s| s.bg(hover_bg).text_color(fg))
                })
                .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    if !active {
                        on_select(window, cx);
                    }
                });

            btn = match item.content {
                SegContent::Label(label) => btn
                    .px_2p5()
                    .text_xs()
                    .text_color(if active { fg } else { muted_fg })
                    .when(active, |el| el.font_medium())
                    .child(div().pb(px(1.)).child(label)),
                SegContent::Icon(icon) => btn.w(px(26.)).child(div().pb(px(1.)).child(
                    Icon::new(icon).with_size(px(13.)).text_color(if active {
                        primary
                    } else {
                        muted_fg
                    }),
                )),
            };

            if active && use_fallback {
                btn = btn.child(
                    div()
                        .absolute()
                        .bottom(px(1.))
                        .left(px(6.))
                        .right(px(6.))
                        .h(px(2.5))
                        .rounded_full()
                        .bg(primary),
                );
            }

            options_row = options_row.child(
                div()
                    .flex_shrink_0()
                    .on_prepaint(move |bounds, _, _| {
                        item_bounds.borrow_mut().set(index, bounds);
                    })
                    .child(btn),
            );
        }

        div()
            .relative()
            .min_w_0()
            .flex_shrink_0()
            .rounded(ROW_RADIUS)
            .border_1()
            .border_color(theme.border)
            .bg(palette::track(cx))
            .p_0p5()
            .on_prepaint(move |bounds, _, _| {
                let mut guard = track_bounds.borrow_mut();
                guard.origin_x = bounds.left();
                guard.origin_y = bounds.top();
            })
            .when_some(animated_rect, |track, (x, y, w, h)| {
                track.child(
                    div()
                        .absolute()
                        .left(px(x))
                        .top(px(y))
                        .w(px(w))
                        .h(px(h))
                        .rounded(inner_radius)
                        .bg(checked_bg),
                )
            })
            .child(options_row)
            .when_some(animated_rect, |track, (x, y, w, h)| {
                let bar_w = Self::accent_bar_width(w);
                let bar_x = x + (w - bar_w) * 0.5;
                let bar_y = y + h - 2.5;
                track.child(
                    div()
                        .absolute()
                        .left(px(bar_x))
                        .top(px(bar_y))
                        .w(px(bar_w))
                        .h(px(2.5))
                        .rounded_full()
                        .bg(primary),
                )
            })
    }
}

/// One labelled sliding segmented control (single-row).
pub fn segmented<T, L>(
    id: impl Into<SharedString>,
    options: &[(T, L)],
    selected: T,
    on_select: impl Fn(&mut ProxyFilterApp, T, &mut Window, &mut Context<ProxyFilterApp>)
        + Clone
        + 'static,
    cx: &Context<ProxyFilterApp>,
) -> Div
where
    T: Clone + PartialEq + 'static,
    L: Into<SharedString> + Clone + 'static,
{
    build_labelled(id.into(), options, selected, false, on_select, cx)
}

/// Labelled sliding segmented control that wraps cleanly onto multiple lines on narrow widths.
pub fn segmented_wrap<T, L>(
    id: impl Into<SharedString>,
    options: &[(T, L)],
    selected: T,
    on_select: impl Fn(&mut ProxyFilterApp, T, &mut Window, &mut Context<ProxyFilterApp>)
        + Clone
        + 'static,
    cx: &Context<ProxyFilterApp>,
) -> Div
where
    T: Clone + PartialEq + 'static,
    L: Into<SharedString> + Clone + 'static,
{
    build_labelled(id.into(), options, selected, true, on_select, cx)
}

fn build_labelled<T, L>(
    id: SharedString,
    options: &[(T, L)],
    selected: T,
    wrap: bool,
    on_select: impl Fn(&mut ProxyFilterApp, T, &mut Window, &mut Context<ProxyFilterApp>)
        + Clone
        + 'static,
    cx: &Context<ProxyFilterApp>,
) -> Div
where
    T: Clone + PartialEq + 'static,
    L: Into<SharedString> + Clone + 'static,
{
    let weak = cx.weak_entity();
    let selected_index = options.iter().position(|(value, _)| *value == selected);
    let items: Vec<SegItem> = options
        .iter()
        .map(|(value, label)| {
            let label: SharedString = label.clone().into();
            let weak = weak.clone();
            let value = value.clone();
            let cb = on_select.clone();
            SegItem {
                content: SegContent::Label(label.clone()),
                tooltip: label,
                on_select: Rc::new(move |window, cx| {
                    let value = value.clone();
                    let cb = cb.clone();
                    let _ = weak.update(cx, |this, cx| {
                        cb(this, value, window, cx);
                        cx.notify();
                    });
                }),
            }
        })
        .collect();
    h_flex().min_w_0().child(SlidingSegmented {
        id,
        compact: false,
        wrap,
        selected: selected_index,
        items,
    })
}

/// Compact icon-only sliding segmented control (used by sidebar footer theme switch).
pub fn segmented_icons<T>(
    id: impl Into<SharedString>,
    options: &[(T, AssetIcon, &'static str)],
    selected: T,
    on_select: impl Fn(&mut ProxyFilterApp, T, &mut Window, &mut Context<ProxyFilterApp>)
        + Clone
        + 'static,
    cx: &Context<ProxyFilterApp>,
) -> Div
where
    T: Clone + PartialEq + 'static,
{
    let id = id.into();
    let weak = cx.weak_entity();
    let selected_index = options.iter().position(|(value, _, _)| *value == selected);
    let items: Vec<SegItem> = options
        .iter()
        .map(|(value, icon, label)| {
            let tip: SharedString = (*label).into();
            let weak = weak.clone();
            let value = value.clone();
            let cb = on_select.clone();
            SegItem {
                content: SegContent::Icon(*icon),
                tooltip: tip,
                on_select: Rc::new(move |window, cx| {
                    let value = value.clone();
                    let cb = cb.clone();
                    let _ = weak.update(cx, |this, cx| {
                        cb(this, value, window, cx);
                        cx.notify();
                    });
                }),
            }
        })
        .collect();
    h_flex().min_w_0().child(SlidingSegmented {
        id,
        compact: true,
        wrap: false,
        selected: selected_index,
        items,
    })
}

/// Sliding segmented control callable from `RenderOnce` views via `WeakEntity<ProxyFilterApp>`.
pub fn segmented_weak<T, L>(
    id: impl Into<SharedString>,
    options: &[(T, L)],
    selected: T,
    wrap: bool,
    owner: &WeakEntity<ProxyFilterApp>,
    on_select: impl Fn(&mut ProxyFilterApp, T, &mut Window, &mut Context<ProxyFilterApp>)
        + Clone
        + 'static,
) -> Div
where
    T: Clone + PartialEq + 'static,
    L: Into<SharedString> + Clone + 'static,
{
    let id = id.into();
    let selected_index = options.iter().position(|(value, _)| *value == selected);
    let items: Vec<SegItem> = options
        .iter()
        .map(|(value, label)| {
            let label: SharedString = label.clone().into();
            let weak = owner.clone();
            let value = value.clone();
            let cb = on_select.clone();
            SegItem {
                content: SegContent::Label(label.clone()),
                tooltip: label,
                on_select: Rc::new(move |window, cx| {
                    let value = value.clone();
                    let cb = cb.clone();
                    let _ = weak.update(cx, |this, cx| {
                        cb(this, value, window, cx);
                        cx.notify();
                    });
                }),
            }
        })
        .collect();
    h_flex().min_w_0().child(SlidingSegmented {
        id,
        compact: false,
        wrap,
        selected: selected_index,
        items,
    })
}

#[cfg(test)]
mod tests {
    use super::{SegBounds, SlidingSegmented};
    use gpui_kit::{point, px, size, Bounds};

    #[test]
    fn accent_bar_width_stays_proportional_and_clamped() {
        assert_eq!(SlidingSegmented::accent_bar_width(24.), 12.);
        assert!((SlidingSegmented::accent_bar_width(40.) - 19.2).abs() < 1e-4);
        assert_eq!(SlidingSegmented::accent_bar_width(120.), 26.);
    }

    #[test]
    fn relative_rect_tracks_2d_wrapped_positions_and_skips_unmeasured() {
        let mut bounds = SegBounds {
            origin_x: px(100.),
            origin_y: px(200.),
            items: Vec::new(),
        };
        assert!(bounds.relative_rect(0).is_none());
        bounds.set(
            1,
            Bounds::new(point(px(140.), px(230.)), size(px(60.), px(26.))),
        );
        assert_eq!(bounds.relative_rect(0), None);
        assert_eq!(bounds.relative_rect(1), Some((40., 30., 60., 26.)));
    }
}
