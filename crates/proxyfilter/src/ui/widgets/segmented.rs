//! Universal Fluent sliding segmented control shared across every mode switch,
//! view style switcher, tab bar, theme selector, and filter strip in the app.
//!
//! Uses `gpui_kit::base::motion::transition_with_status` + `on_prepaint` bounds
//! tracking — the exact same motion engine and cubic-bezier curve as the sidebar
//! navigation rail — so switching any option smoothly glides the raised
//! selection thumb to the active item. As in Argus, the thumb is a face with a
//! 1 px stroke (and a soft shadow in the light theme), with no accent bar under
//! the text: the label stays on the track's middle, the same line as the text
//! of every button beside the control.
use crate::i18n::shell as tr;
use crate::ui::tokens::{self, BODY, ROW_RADIUS};
use crate::ui::{palette, ProxyFilterApp};
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::base::animation::cubic_bezier;
use gpui_kit::base::motion::{transition_with_status, MotionStatus, Transition};
use gpui_kit::base::ElementExt;
use gpui_kit::component::{
    h_flex, theme::ActiveTheme, tooltip::Tooltip, v_flex, Icon, Sizable, StyledExt,
};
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
    /// Store one item's place; true when an item measured before has moved.
    fn set(&mut self, index: usize, bounds: Bounds<Pixels>) -> bool {
        if self.items.len() <= index {
            self.items.resize(index + 1, Bounds::default());
        }
        let old = std::mem::replace(&mut self.items[index], bounds);
        old.size.width > px(0.) && old != bounds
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
    /// An icon with its name.
    Tab(AssetIcon, SharedString),
}

/// Accessible name for one segmented choice. Selection state is part of the
/// name so a screen reader can tell which option is active without relying on
/// the visual thumb. Both templates come from the localized catalog.
fn segmented_accessible_name(label: &str, selected: bool) -> String {
    if selected {
        tr::segment_selected(label)
    } else {
        tr::segment_unselected(label)
    }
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
    /// Items to a row; the strip stays on one row when they all fit in it.
    per_row: usize,
    selected: Option<usize>,
    items: Vec<SegItem>,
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
        let stroke = theme.border;
        let dark = theme.is_dark();
        let fg = theme.foreground;
        let muted_fg = theme.muted_foreground;
        let use_fallback = animated_rect.is_none();

        let track_bounds = bounds_ref.clone();
        let new_row = || {
            h_flex()
                .relative()
                .items_center()
                .gap_0p5()
                .when(self.wrap, |row| row.flex_wrap())
        };
        let mut rows = vec![];
        let mut options_row = new_row();

        for (index, item) in self.items.into_iter().enumerate() {
            if index > 0 && index % self.per_row == 0 {
                rows.push(std::mem::replace(&mut options_row, new_row()));
            }
            let active = self.selected == Some(index);
            let item_bounds = bounds_ref.clone();
            let tip = item.tooltip;
            let on_select = item.on_select;
            // A screen reader must hear both the choice and whether it is the
            // active one; the visual thumb is not exposed to assistive tech.
            let accessible = match &item.content {
                SegContent::Label(label) | SegContent::Tab(_, label) => {
                    segmented_accessible_name(label, active)
                }
                SegContent::Icon(_) => segmented_accessible_name(&tip, active),
            };
            // A tooltip that repeats the visible label adds nothing.
            let show_tip = match &item.content {
                SegContent::Label(label) | SegContent::Tab(_, label) => *label != tip,
                SegContent::Icon(_) => true,
            };

            let mut btn = h_flex()
                .id((self.id.clone(), index))
                .relative()
                .h(item_h)
                .items_center()
                .justify_center()
                .rounded(inner_radius)
                .cursor_pointer()
                .tab_index(0)
                .focus_visible(|s| s.border_2().border_color(primary))
                .role(Role::RadioButton)
                .aria_toggled(if active {
                    Toggled::True
                } else {
                    Toggled::False
                })
                .aria_selected(active)
                .aria_label(accessible)
                .when(active && use_fallback, |el| {
                    el.bg(checked_bg).border_1().border_color(stroke)
                })
                .when(!active, |el| {
                    el.hover(move |s| s.bg(hover_bg).text_color(fg))
                })
                .when(show_tip, |el| {
                    el.tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                })
                // GPUI delivers mouse, Enter, Space and AccessKit activation here.
                .on_click(move |_, window, cx| {
                    if !active {
                        on_select(window, cx);
                    }
                });

            btn = match item.content {
                SegContent::Label(label) => btn
                    .px_2p5()
                    .text_size(BODY)
                    .text_color(if active { fg } else { muted_fg })
                    .when(active, |el| el.font_medium())
                    .child(super::label::label(label)),
                SegContent::Icon(icon) => {
                    btn.w(px(26.))
                        .child(Icon::new(icon).with_size(px(13.)).text_color(if active {
                            primary
                        } else {
                            muted_fg
                        }))
                }
                SegContent::Tab(icon, label) => btn
                    .px(px(TAB_PAD))
                    .gap(px(TAB_GAP))
                    .text_size(BODY)
                    .text_color(if active { fg } else { muted_fg })
                    .when(active, |el| el.font_medium())
                    .child(
                        Icon::new(icon)
                            .with_size(px(TAB_ICON))
                            .text_color(if active { primary } else { muted_fg }),
                    )
                    .child(super::label::label(label)),
            };

            options_row = options_row.child(
                div()
                    .flex_shrink_0()
                    .on_prepaint(move |bounds, window, _| {
                        // The open tab can land on another row when the window
                        // is resized; draw the thumb again at its new place.
                        if item_bounds.borrow_mut().set(index, bounds) && active {
                            window.on_next_frame(|window, _| window.refresh());
                        }
                    })
                    .child(btn),
            );
        }

        div()
            .relative()
            .min_w_0()
            // A wrapping strip has to be allowed to narrow, or its long names
            // run past the edge of the window instead of folding.
            .when(self.wrap, |track| track.max_w_full())
            .when(!self.wrap, |track| track.flex_shrink_0())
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
                        .bg(checked_bg)
                        .border_1()
                        .border_color(stroke)
                        .when(!dark, |thumb| thumb.shadow(thumb_shadow())),
                )
            })
            .child(v_flex().gap_0p5().children(rows).child(options_row))
    }
}

/// Argus's lift for the chosen option: 1 px down, 2 px blur, 8 % black.
fn thumb_shadow() -> Vec<BoxShadow> {
    vec![BoxShadow {
        color: hsla(0., 0., 0., 0.08),
        offset: point(px(0.), px(1.)),
        blur_radius: px(2.),
        spread_radius: px(0.),
        inset: false,
    }]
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
    h_flex().min_w_0().max_w_full().child(SlidingSegmented {
        id,
        compact: false,
        wrap,
        per_row: usize::MAX,
        selected: selected_index,
        items,
    })
}

const TAB_PAD: f32 = 7.;
const TAB_GAP: f32 = 5.;
const TAB_ICON: f32 = 14.;
/// Space between tabs, and the track's padding and border on both sides.
const TAB_SPACING: f32 = 2.;
const TRACK_EDGES: f32 = 6.;

/// How many tabs go on one row so that every row fits `room`: all of them when
/// they can, otherwise as few even rows as possible, never a stray last tab.
fn tabs_per_row(widths: &[f32], room: f32) -> usize {
    let fits = |row: &[f32]| {
        let gaps = TAB_SPACING * row.len().saturating_sub(1) as f32;
        row.iter().sum::<f32>() + gaps + TRACK_EDGES <= room
    };
    let count = widths.len().max(1);
    (1..=count)
        .map(|rows| count.div_ceil(rows))
        .find(|per_row| widths.chunks(*per_row).all(fits))
        .unwrap_or(1)
}

/// A strip of tabs, each an icon with its name, on as many even rows as `room`
/// needs.
pub fn segmented_tabs<T>(
    id: impl Into<SharedString>,
    options: &[(T, AssetIcon, &'static str)],
    selected: T,
    room: Pixels,
    on_select: impl Fn(&mut ProxyFilterApp, T, &mut Window, &mut Context<ProxyFilterApp>)
        + Clone
        + 'static,
    cx: &Context<ProxyFilterApp>,
) -> Div
where
    T: Clone + PartialEq + 'static,
{
    let weak = cx.weak_entity();
    let selected_index = options.iter().position(|(value, _, _)| *value == selected);
    let widths: Vec<f32> = options
        .iter()
        .map(|(_, _, name)| TAB_ICON + TAB_GAP + TAB_PAD * 2. + super::label::planned_width(name))
        .collect();
    let room = f32::from(room);
    let items = options
        .iter()
        .map(|(value, icon, label)| {
            let label: SharedString = (*label).into();
            let (weak, value, cb) = (weak.clone(), value.clone(), on_select.clone());
            SegItem {
                content: SegContent::Tab(*icon, label.clone()),
                tooltip: label,
                on_select: Rc::new(move |window, cx| {
                    let _ = weak.update(cx, |this, cx| {
                        cb(this, value.clone(), window, cx);
                        cx.notify();
                    });
                }),
            }
        })
        .collect();
    h_flex().min_w_0().child(SlidingSegmented {
        id: id.into(),
        compact: false,
        wrap: false,
        per_row: tabs_per_row(&widths, room),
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
        per_row: usize::MAX,
        selected: selected_index,
        items,
    })
}

#[cfg(test)]
mod tests {
    use super::{segmented_accessible_name, tabs_per_row, SegBounds};
    use crate::i18n::{with_locale, Locale};
    use gpui_kit::{point, px, size, Bounds};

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

    #[test]
    fn tabs_share_even_rows_only_when_one_row_is_too_narrow() {
        let tabs = [80.; 11];
        assert_eq!(tabs_per_row(&tabs, 906.), 11);
        assert_eq!(tabs_per_row(&tabs, 905.), 6);
        assert_eq!(tabs_per_row(&tabs, 420.), 4);
        assert_eq!(tabs_per_row(&tabs, 10.), 1);
        assert_eq!(tabs_per_row(&[], 10.), 1);
    }

    #[test]
    fn every_segmented_option_names_itself_and_reports_selection() {
        let selected = segmented_accessible_name("Dark", true);
        let unselected = segmented_accessible_name("Light", false);
        assert_ne!(selected, unselected);
        assert!(selected.contains("Dark"));
        assert!(unselected.contains("Light"));
        assert_ne!(selected, "Dark", "selection state must be part of the name");
    }

    #[test]
    fn selection_state_is_named_in_every_language() {
        for locale in Locale::ALL {
            with_locale(locale, || {
                let selected = segmented_accessible_name("Dark", true);
                let unselected = segmented_accessible_name("Dark", false);
                assert_ne!(
                    selected, unselected,
                    "locale {locale:?} lost selection state"
                );
                assert!(selected.contains("Dark"));
                assert!(unselected.contains("Dark"));
            });
        }
    }
}
