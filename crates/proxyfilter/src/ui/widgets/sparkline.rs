//! Compact GPU smooth dual-curve 60-second traffic sparkline with hover crosshair.
use gpui_kit::{
    canvas, fill, point, px, size, Bounds, Div, Hsla, ParentElement, PathBuilder, Pixels, Styled,
};
use std::cell::Cell;
use std::rc::Rc;

/// Fixed 60-second rolling window (1 sample/sec) so memory and draw cost stay O(1).
pub(in crate::ui) const WINDOW_SECS: usize = 60;

/// Pad or trim a series to exactly `WINDOW_SECS` samples, right-aligned to "now".
pub(in crate::ui) fn window_60s(values: &[f64]) -> [f64; WINDOW_SECS] {
    let mut out = [0.0_f64; WINDOW_SECS];
    let take = values.len().min(WINDOW_SECS);
    let src = &values[values.len().saturating_sub(take)..];
    let dst_offset = WINDOW_SECS - take;
    for (i, &v) in src.iter().enumerate() {
        out[dst_offset + i] = if v.is_finite() && v > 0.0 { v } else { 0.0 };
    }
    out
}

/// Build normalized `(x_fraction, y_fraction)` coordinates (`0.0` baseline .. `1.0` peak)
/// against a shared `peak` so upload and download curves share the same vertical scale.
pub(in crate::ui) fn normalize_with_peak(values: &[f64], peak: f64) -> Vec<(f32, f32)> {
    if values.is_empty() {
        return Vec::new();
    }
    let denom = if peak.is_finite() && peak > 0.0 {
        peak
    } else {
        1.0
    };
    let last = values.len().saturating_sub(1).max(1) as f32;
    values
        .iter()
        .enumerate()
        .map(|(i, &v)| {
            let x = if values.len() == 1 {
                1.0
            } else {
                i as f32 / last
            };
            let y = if v.is_finite() && v > 0.0 {
                (v / denom).clamp(0.0, 1.0) as f32
            } else {
                0.0
            };
            (x, y)
        })
        .collect()
}

/// Monotone-clamped Catmull-Rom subdivision so curves stay silky-smooth and never
/// overshoot above `1.0` or dip below `0.0`.
pub(in crate::ui) fn smooth_spline(pts: &[(f32, f32)], steps: usize) -> Vec<(f32, f32)> {
    if pts.len() < 2 || steps <= 1 {
        return pts.to_vec();
    }
    let n = pts.len();
    let mut out = Vec::with_capacity((n - 1) * steps + 1);
    for i in 0..(n - 1) {
        let p0 = pts[i.saturating_sub(1)];
        let p1 = pts[i];
        let p2 = pts[i + 1];
        let p3 = pts[(i + 2).min(n - 1)];

        let min_y = p1.1.min(p2.1);
        let max_y = p1.1.max(p2.1);

        out.push(p1);
        for s in 1..steps {
            let t = s as f32 / steps as f32;
            let t2 = t * t;
            let t3 = t2 * t;
            let x = p1.0 + (p2.0 - p1.0) * t;
            let y_raw = 0.5
                * ((2.0 * p1.1)
                    + (-p0.1 + p2.1) * t
                    + (2.0 * p0.1 - 5.0 * p1.1 + 4.0 * p2.1 - p3.1) * t2
                    + (-p0.1 + 3.0 * p1.1 - 3.0 * p2.1 + p3.1) * t3);
            let y = y_raw.clamp(min_y, max_y).clamp(0.0, 1.0);
            out.push((x, y));
        }
    }
    if let Some(&last) = pts.last() {
        out.push(last);
    }
    out
}

/// Clean transparent 60-second dual-line smooth traffic chart with subtle horizontal
/// guide lines and optional hover crosshair + curve highlight dots.
#[allow(clippy::too_many_arguments)]
pub(in crate::ui) fn dual_sparkline(
    up_window: [f64; WINDOW_SECS],
    down_window: [f64; WINDOW_SECS],
    up_color: Hsla,
    down_color: Hsla,
    guide_color: Hsla,
    hover_slot: Option<usize>,
    bounds_out: Rc<Cell<Bounds<Pixels>>>,
    height: Pixels,
) -> Div {
    let peak = up_window
        .iter()
        .chain(down_window.iter())
        .copied()
        .fold(0.0_f64, f64::max);

    let up_raw = normalize_with_peak(&up_window, peak);
    let down_raw = normalize_with_peak(&down_window, peak);
    let up_smooth = smooth_spline(&up_raw, 4);
    let down_smooth = smooth_spline(&down_raw, 4);

    gpui_kit::div()
        .relative()
        .w_full()
        .h(height)
        .overflow_hidden()
        .child(
            canvas(
                move |_, _, _| {},
                move |bounds, _, window, _| {
                    bounds_out.set(bounds);
                    let w = f32::from(bounds.size.width);
                    let h = f32::from(bounds.size.height);
                    if w <= 6.0 || h <= 6.0 {
                        return;
                    }
                    let pad_x = 2.0_f32;
                    let top_pad = 4.0_f32;
                    let bot_pad = 3.0_f32;
                    let usable_w = (w - pad_x * 2.0).max(2.0);
                    let usable_h = (h - top_pad - bot_pad).max(2.0);

                    // Subtle top and middle horizontal reference lines (no heavy box)
                    for frac in [0.0_f32, 0.5_f32] {
                        let y = bounds.top() + px(top_pad + frac * usable_h);
                        let mut rule = PathBuilder::stroke(px(1.0));
                        rule.move_to(point(bounds.left() + px(pad_x), y));
                        rule.line_to(point(bounds.right() - px(pad_x), y));
                        if let Ok(path) = rule.build() {
                            window.paint_path(path, guide_color);
                        }
                    }

                    let to_pt = |(xf, yf): &(f32, f32)| {
                        point(
                            bounds.left() + px(pad_x + *xf * usable_w),
                            bounds.top() + px(top_pad + (1.0 - *yf) * usable_h),
                        )
                    };

                    // Paint upload (amber) then download (sky blue) smooth strokes
                    for (pts, color) in [(&up_smooth, up_color), (&down_smooth, down_color)] {
                        if pts.len() < 2 {
                            continue;
                        }
                        let mut line = PathBuilder::stroke(px(1.75));
                        line.move_to(to_pt(&pts[0]));
                        for p in &pts[1..] {
                            line.line_to(to_pt(p));
                        }
                        if let Ok(path) = line.build() {
                            window.paint_path(path, color.opacity(0.95));
                        }
                    }

                    // Hover crosshair + curve sample dots
                    if let Some(slot) = hover_slot.filter(|&s| s < WINDOW_SECS) {
                        let up_pt = to_pt(&up_raw[slot]);
                        let down_pt = to_pt(&down_raw[slot]);

                        let mut cursor = PathBuilder::stroke(px(1.0));
                        cursor.move_to(point(up_pt.x, bounds.top() + px(top_pad)));
                        cursor.line_to(point(up_pt.x, bounds.bottom() - px(bot_pad)));
                        if let Ok(path) = cursor.build() {
                            window.paint_path(path, guide_color.opacity(1.8));
                        }

                        for (pt, color) in [(up_pt, up_color), (down_pt, down_color)] {
                            let dot = Bounds::new(
                                point(pt.x - px(2.75), pt.y - px(2.75)),
                                size(px(5.5), px(5.5)),
                            );
                            window.paint_quad(fill(dot, color).corner_radii(px(2.75)));
                        }
                    }
                },
            )
            .size_full(),
        )
}

/// The sample nearest a pointer `x` (window coordinates) on a KPI sparkline,
/// whose samples span the whole width of `bounds`.
pub(in crate::ui) fn sample_at(bounds: Bounds<Pixels>, x: Pixels, len: usize) -> Option<usize> {
    let w = f32::from(bounds.size.width);
    let left = f32::from(bounds.left());
    let x = f32::from(x);
    if len == 0 || !w.is_finite() || w <= 4.0 || !left.is_finite() || !x.is_finite() {
        return None;
    }
    let dx = x - left;
    if !dx.is_finite() {
        return None;
    }
    let rel = (dx / w).clamp(0.0, 1.0);
    Some((rel * (len - 1) as f32).round() as usize)
}

/// Single-series smooth mini sparkline used by Overview KPI cards. `hover`
/// marks a sample, and `bounds_out` receives the drawn area for [`sample_at`].
pub(in crate::ui) fn sparkline(
    values: Vec<f64>,
    color: Hsla,
    height: Pixels,
    hover: Option<usize>,
    bounds_out: Rc<Cell<Bounds<Pixels>>>,
) -> Div {
    let peak = values
        .iter()
        .copied()
        .filter(|v| v.is_finite() && *v > 0.0)
        .fold(0.0_f64, f64::max);
    let raw = normalize_with_peak(&values, peak);
    let smooth = smooth_spline(&raw, 4);

    gpui_kit::div()
        .relative()
        .w_full()
        .h(height)
        .overflow_hidden()
        .child(
            canvas(
                move |_, _, _| {},
                move |bounds, _, window, _| {
                    bounds_out.set(bounds);
                    let w = f32::from(bounds.size.width);
                    let h = f32::from(bounds.size.height);
                    if w <= 4.0 || h <= 4.0 {
                        return;
                    }
                    let top_pad = 3.0_f32;
                    let bot_pad = 2.0_f32;
                    let usable_h = (h - top_pad - bot_pad).max(2.0);
                    let base_y = bounds.top() + px(h - bot_pad);

                    let mut base = PathBuilder::stroke(px(1.0));
                    base.move_to(point(bounds.left(), base_y));
                    base.line_to(point(bounds.right(), base_y));
                    if let Ok(path) = base.build() {
                        window.paint_path(path, color.opacity(0.24));
                    }

                    let to_pt = |(xf, yf): &(f32, f32)| {
                        point(
                            bounds.left() + px(*xf * w),
                            bounds.top() + px(top_pad + (1.0 - *yf) * usable_h),
                        )
                    };
                    let marked = hover.and_then(|slot| raw.get(slot)).map(to_pt);
                    if let Some(at) = marked {
                        // Kept inside the card at both ends of the curve.
                        let x =
                            at.x.max(bounds.left() + px(3.5))
                                .min(bounds.right() - px(3.5));
                        let rule = Bounds::new(
                            point(x - px(0.5), bounds.top()),
                            size(px(1.0), px(h - bot_pad)),
                        );
                        window.paint_quad(fill(rule, color.opacity(0.7)));
                    }

                    if smooth.len() < 2 || peak <= 0.0 {
                        return;
                    }

                    let mut area = PathBuilder::fill();
                    let first = to_pt(&smooth[0]);
                    area.move_to(point(first.x, base_y));
                    area.line_to(first);
                    for p in &smooth[1..] {
                        area.line_to(to_pt(p));
                    }
                    let last = to_pt(smooth.last().unwrap());
                    area.line_to(point(last.x, base_y));
                    area.close();
                    if let Ok(path) = area.build() {
                        window.paint_path(path, color.opacity(0.14));
                    }

                    let mut line = PathBuilder::stroke(px(1.6));
                    line.move_to(first);
                    for p in &smooth[1..] {
                        line.line_to(to_pt(p));
                    }
                    if let Ok(path) = line.build() {
                        window.paint_path(path, color.opacity(0.95));
                    }

                    let tip = Bounds::new(
                        point(last.x - px(2.25), last.y - px(2.25)),
                        size(px(4.5), px(4.5)),
                    );
                    window.paint_quad(fill(tip, color).corner_radii(px(2.25)));

                    if let Some(at) = marked {
                        let x =
                            at.x.max(bounds.left() + px(3.5))
                                .min(bounds.right() - px(3.5));
                        let dot =
                            Bounds::new(point(x - px(3.5), at.y - px(3.5)), size(px(7.0), px(7.0)));
                        window.paint_quad(fill(dot, color).corner_radii(px(3.5)));
                    }
                },
            )
            .size_full(),
        )
}

#[cfg(test)]
mod tests {
    use super::{normalize_with_peak, sample_at, smooth_spline, window_60s, WINDOW_SECS};
    use gpui_kit::{point, px, size, Bounds};

    #[test]
    fn a_pointer_on_a_sparkline_picks_the_nearest_sample() {
        let b = Bounds::new(point(px(10.), px(0.)), size(px(100.), px(40.)));
        assert_eq!(sample_at(b, px(10.), 11), Some(0));
        assert_eq!(sample_at(b, px(62.), 11), Some(5));
        assert_eq!(sample_at(b, px(500.), 11), Some(10));
        assert_eq!(sample_at(b, px(50.), 0), None);
        assert_eq!(sample_at(Bounds::default(), px(0.), 3), None);
    }

    #[test]
    fn non_finite_sparkline_coordinates_return_none() {
        let b = Bounds::new(point(px(10.), px(0.)), size(px(100.), px(40.)));
        assert_eq!(sample_at(b, px(f32::NAN), 11), None);
        let inf_w = Bounds::new(point(px(0.), px(0.)), size(px(f32::INFINITY), px(40.)));
        assert_eq!(sample_at(inf_w, px(20.), 11), None);
        let nan_origin = Bounds::new(point(px(f32::NAN), px(0.)), size(px(100.), px(40.)));
        assert_eq!(sample_at(nan_origin, px(20.), 11), None);
    }

    #[test]
    fn window_pads_left_and_keeps_latest_60_samples() {
        let short = window_60s(&[10.0, 20.0]);
        assert_eq!(short[WINDOW_SECS - 2], 10.0);
        assert_eq!(short[WINDOW_SECS - 1], 20.0);
        assert_eq!(short[0], 0.0);

        let long: Vec<f64> = (0..100).map(|i| i as f64).collect();
        let trimmed = window_60s(&long);
        assert_eq!(trimmed[0], 40.0);
        assert_eq!(trimmed[WINDOW_SECS - 1], 99.0);
    }

    #[test]
    fn smooth_spline_never_overshoots_unit_bounds() {
        let raw = normalize_with_peak(&[0.0, 100.0, 0.0, 100.0, 50.0, 0.0], 100.0);
        let smooth = smooth_spline(&raw, 4);
        assert!(smooth.len() > raw.len());
        for &(_, y) in &smooth {
            assert!((0.0..=1.0).contains(&y), "y out of bounds: {y}");
        }
    }
}
