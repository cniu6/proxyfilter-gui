//! Two overlapping area series over time with a value axis, time labels and a
//! hover readout. Drawn with [`PathBuilder`] so a chart that changes every second
//! does not fill gpui's tessellated-shape cache (which kept growing the
//! process while the overview stayed open).
use gpui_kit::{
    canvas, div, fill, point, px, relative, size, Bounds, Div, Hsla, ParentElement, PathBuilder,
    Pixels, SharedString, Styled,
};
use std::cell::Cell;
use std::rc::Rc;

/// Width kept for the value labels left of the plot.
pub(in crate::ui) const AXIS_W: f32 = 84.;
/// Height kept for the time labels under the plot.
const TIME_H: f32 = 20.;
/// Value gridlines, including the baseline.
const ROWS: usize = 4;
/// Time labels along the bottom.
const TIME_TICKS: usize = 4;
/// Room a middle time label is centred in.
const TIME_LABEL_W: f32 = 80.;

/// One filled series.
pub(in crate::ui) struct Series {
    pub name: SharedString,
    pub values: Vec<f64>,
    pub color: Hsla,
    pub fill_opacity: f32,
}

/// Colours of the frame around the data.
#[derive(Clone, Copy)]
pub(in crate::ui) struct Frame {
    pub grid: Hsla,
    pub text: Hsla,
    pub panel: Hsla,
    pub border: Hsla,
    pub label_size: Pixels,
}

/// A round top for the value axis: 1, 2, 2.5 or 5 times a power of ten of
/// the unit the labels use. Rates step up by 1024, so the top is picked in
/// that unit and "2 MiB/s" does not come out as "2000 KiB/s".
pub(in crate::ui) fn nice_top(peak: f64) -> f64 {
    if !peak.is_finite() || peak <= 0. {
        return 1.;
    }
    let mut unit = 1.;
    while peak / unit >= 1024. && unit <= f64::MAX / 1024. {
        unit *= 1024.;
    }
    let top = decimal_top(peak / unit) * unit;
    if top.is_finite() {
        top
    } else {
        peak
    }
}

fn decimal_top(peak: f64) -> f64 {
    let step = peak / ROWS as f64;
    let magnitude = 10f64.powf(step.log10().floor());
    let nice = [1., 2., 2.5, 5., 10.]
        .into_iter()
        .map(|m| m * magnitude)
        .find(|candidate| *candidate >= step)
        .unwrap_or(10. * magnitude);
    nice * ROWS as f64
}

/// Sample index under a pointer `x` (window coordinates) within `bounds`.
pub(in crate::ui) fn slot_at(bounds: Bounds<Pixels>, x: Pixels, len: usize) -> Option<usize> {
    let width = f32::from(bounds.size.width);
    let left = f32::from(bounds.left());
    let x = f32::from(x);
    if len == 0 || !width.is_finite() || !left.is_finite() || !x.is_finite() {
        return None;
    }
    let plot_w = width - AXIS_W;
    if !plot_w.is_finite() || plot_w <= 4. {
        return None;
    }
    let rel = (x - left - AXIS_W) / plot_w;
    if !rel.is_finite() || !(0. ..=1.).contains(&rel) {
        return None;
    }
    let last = len.saturating_sub(1);
    Some(((rel * last as f32).round() as usize).min(last))
}

/// The chart. `bounds_out` receives the drawn area so the caller can map a
/// pointer to a sample with [`slot_at`].
#[allow(clippy::too_many_arguments)]
pub(in crate::ui) fn rate_chart(
    labels: Vec<SharedString>,
    series: Vec<Series>,
    format: fn(f64) -> String,
    hover: Option<usize>,
    bounds_out: Rc<Cell<Bounds<Pixels>>>,
    frame: Frame,
    height: Pixels,
) -> Div {
    let len = labels.len();
    let peak = series
        .iter()
        .flat_map(|s| s.values.iter().copied())
        .filter(|v| v.is_finite())
        .fold(0., f64::max);
    let top = nice_top(peak);
    let plot_bottom = 1. - TIME_H / f32::from(height).max(TIME_H + 1.);

    let mut root = div().relative().w_full().h(height);
    // Value labels, top to bottom.
    for row in 0..=ROWS {
        let frac = row as f32 / ROWS as f32;
        let value = top * (1. - f64::from(frac));
        root = root.child(
            div()
                .absolute()
                .left_0()
                .w(px(AXIS_W - 8.))
                .top(relative(frac * plot_bottom))
                .mt(px(-7.))
                .text_right()
                .whitespace_nowrap()
                .text_size(frame.label_size)
                .text_color(frame.text)
                .child(format(value)),
        );
    }
    // Time labels under the plot, on a track as wide as the plot.
    if len > 0 {
        let mut track = div()
            .absolute()
            .left(px(AXIS_W))
            .right_0()
            .bottom_0()
            .h(px(TIME_H));
        let ticks = TIME_TICKS.min(len);
        for k in 0..ticks {
            let index = if ticks == 1 {
                len - 1
            } else {
                k * (len - 1) / (ticks - 1)
            };
            let text = div()
                .text_size(frame.label_size)
                .text_color(frame.text)
                .child(labels[index].clone());
            // The outer labels sit on the edges so they never spill over.
            let label = if k == 0 {
                div().absolute().bottom_0().left_0().child(text)
            } else if k == ticks - 1 {
                div().absolute().bottom_0().right_0().child(text)
            } else {
                let frac = index as f32 / (len - 1).max(1) as f32;
                div()
                    .absolute()
                    .bottom_0()
                    .left(relative(frac))
                    .w(px(TIME_LABEL_W))
                    .ml(px(-TIME_LABEL_W / 2.))
                    .flex()
                    .justify_center()
                    .child(text)
            };
            track = track.child(label);
        }
        root = root.child(track);
    }

    let values: Vec<(Vec<f64>, Hsla, f32)> = series
        .iter()
        .map(|s| (s.values.clone(), s.color, s.fill_opacity))
        .collect();
    root = root.child(
        canvas(
            move |_, _, _| {},
            move |bounds, _, window, _| {
                bounds_out.set(bounds);
                let w = f32::from(bounds.size.width) - AXIS_W;
                let h = f32::from(bounds.size.height) - TIME_H;
                if w <= 4. || h <= 4. {
                    return;
                }
                let left = bounds.left() + px(AXIS_W);
                let top_y = bounds.top();
                let x_of = |i: usize, n: usize| {
                    if n <= 1 {
                        left + px(w)
                    } else {
                        left + px(w * i as f32 / (n - 1) as f32)
                    }
                };
                let y_of = |v: f64| top_y + px(h * (1. - (v.max(0.) / top).clamp(0., 1.) as f32));
                for row in 0..=ROWS {
                    let y = top_y + px(h * row as f32 / ROWS as f32);
                    let mut line = PathBuilder::stroke(px(1.));
                    line.move_to(point(left, y));
                    line.line_to(point(left + px(w), y));
                    if let Ok(path) = line.build() {
                        window.paint_path(path, frame.grid);
                    }
                }
                for (vals, color, fill_opacity) in &values {
                    let n = vals.len();
                    if n < 2 {
                        continue;
                    }
                    let base = top_y + px(h);
                    let mut area = PathBuilder::fill();
                    area.move_to(point(x_of(0, n), base));
                    for (i, v) in vals.iter().enumerate() {
                        area.line_to(point(x_of(i, n), y_of(*v)));
                    }
                    area.line_to(point(x_of(n - 1, n), base));
                    area.close();
                    if let Ok(path) = area.build() {
                        window.paint_path(path, color.opacity(*fill_opacity));
                    }
                    let mut line = PathBuilder::stroke(px(1.5));
                    line.move_to(point(x_of(0, n), y_of(vals[0])));
                    for (i, v) in vals.iter().enumerate().skip(1) {
                        line.line_to(point(x_of(i, n), y_of(*v)));
                    }
                    if let Ok(path) = line.build() {
                        window.paint_path(path, *color);
                    }
                }
                if let Some(slot) = hover.filter(|&s| s < len) {
                    let x = x_of(slot, len);
                    let mut cursor = PathBuilder::stroke(px(1.));
                    cursor.move_to(point(x, top_y));
                    cursor.line_to(point(x, top_y + px(h)));
                    if let Ok(path) = cursor.build() {
                        window.paint_path(path, frame.text.opacity(0.5));
                    }
                    for (vals, color, _) in &values {
                        if let Some(v) = vals.get(slot) {
                            let y = y_of(*v);
                            let dot =
                                Bounds::new(point(x - px(3.), y - px(3.)), size(px(6.), px(6.)));
                            window.paint_quad(fill(dot, *color).corner_radii(px(3.)));
                        }
                    }
                }
            },
        )
        .absolute()
        .size_full(),
    );
    if let Some(slot) = hover.filter(|&s| s < len) {
        let frac = if len <= 1 {
            1.
        } else {
            slot as f32 / (len - 1) as f32
        };
        let mut card = div()
            .absolute()
            .top(px(4.))
            .px_2()
            .py_1()
            .rounded(px(6.))
            .bg(frame.panel)
            .border_1()
            .border_color(frame.border)
            .text_size(frame.label_size)
            .text_color(frame.text)
            .child(labels[slot].clone());
        for s in &series {
            let value = s.values.get(slot).copied().unwrap_or(0.);
            card = card.child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(div().size_2().rounded_full().bg(s.color))
                    .child(format!("{} {}", s.name, format(value))),
            );
        }
        // Keep the readout beside the cursor, on the side with room.
        let card = if frac > 0.5 {
            card.right(relative(1. - frac)).mr(px(10.))
        } else {
            card.left(relative(frac)).ml(px(10.))
        };
        root = root.child(
            div()
                .absolute()
                .left(px(AXIS_W))
                .right_0()
                .top_0()
                .bottom(px(TIME_H))
                .child(card),
        );
    }
    root
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn value_axis_tops_out_at_a_round_number() {
        assert_eq!(nice_top(0.), 1.);
        assert_eq!(nice_top(589.3), 800.);
        assert_eq!(nice_top(350.), 400.);
        // 1.03 MiB/s in KiB/s tops out at 2 MiB/s, not 2000 KiB/s.
        assert_eq!(nice_top(1060.), 2048.);
        assert_eq!(nice_top(9.), 10.);
        assert!(nice_top(1234.) >= 1234.);
    }

    #[test]
    fn pointer_maps_to_the_nearest_sample() {
        let b = Bounds::new(point(px(0.), px(0.)), size(px(AXIS_W + 100.), px(200.)));
        assert_eq!(slot_at(b, px(AXIS_W), 11), Some(0));
        assert_eq!(slot_at(b, px(AXIS_W + 100.), 11), Some(10));
        assert_eq!(slot_at(b, px(AXIS_W + 52.), 11), Some(5));
        assert_eq!(slot_at(b, px(10.), 11), None);
        assert_eq!(slot_at(b, px(AXIS_W + 50.), 0), None);
    }

    #[test]
    fn non_finite_rate_chart_coordinates_and_extreme_peaks_stay_bounded() {
        let b = Bounds::new(point(px(0.), px(0.)), size(px(AXIS_W + 100.), px(200.)));
        assert_eq!(slot_at(b, px(f32::NAN), 11), None);
        let inf_w = Bounds::new(point(px(0.), px(0.)), size(px(f32::INFINITY), px(200.)));
        assert_eq!(slot_at(inf_w, px(AXIS_W + 20.), 11), None);
        assert!(nice_top(f64::MAX).is_finite());
        assert_eq!(nice_top(f64::NAN), 1.);
        assert_eq!(nice_top(f64::INFINITY), 1.);
    }
}
