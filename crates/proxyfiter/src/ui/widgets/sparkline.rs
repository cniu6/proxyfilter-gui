//! Compact GPU vector sparkline rendered with `canvas` + `PathBuilder`.
use gpui_kit::{
    canvas, fill, linear_color_stop, linear_gradient, point, px, size, App, Bounds, Div, Hsla,
    ParentElement, PathBuilder, Pixels, Styled,
};

/// Build normalized `(x_fraction, y_fraction)` coordinates (`0.0` baseline .. `1.0` peak).
pub(in crate::ui) fn normalize_series(values: &[f64]) -> (Vec<(f32, f32)>, f64) {
    if values.is_empty() {
        return (Vec::new(), 0.0);
    }
    let peak = values
        .iter()
        .copied()
        .filter(|v| v.is_finite() && *v > 0.0)
        .fold(0.0_f64, f64::max);
    let denom = if peak > 0.0 { peak } else { 1.0 };
    let last = values.len().saturating_sub(1).max(1) as f32;
    let pts = values
        .iter()
        .enumerate()
        .map(|(i, &v)| {
            let x = if values.len() == 1 {
                1.0
            } else {
                i as f32 / last
            };
            let clamped = if v.is_finite() && v > 0.0 {
                (v / denom).clamp(0.0, 1.0) as f32
            } else {
                0.0
            };
            (x, clamped)
        })
        .collect();
    (pts, peak)
}

/// Argus-inspired mini telemetry curve with faint scale rule, soft under-fill, and tip dot.
pub(in crate::ui) fn sparkline(values: Vec<f64>, color: Hsla, height: Pixels, cx: &App) -> Div {
    let _ = cx;
    let (points, peak) = normalize_series(&values);
    let bg = linear_gradient(
        180.,
        linear_color_stop(color.opacity(0.14), 0.0),
        linear_color_stop(color.opacity(0.0), 1.0),
    );
    gpui_kit::div()
        .relative()
        .w_full()
        .h(height)
        .overflow_hidden()
        .when_background(peak > 0.0, bg)
        .child(
            canvas(
                move |_, _, _| {},
                move |bounds, _, window, _| {
                    let w = f32::from(bounds.size.width);
                    let h = f32::from(bounds.size.height);
                    if w <= 4.0 || h <= 4.0 {
                        return;
                    }
                    let top_pad = 3.0_f32;
                    let bot_pad = 2.0_f32;
                    let usable_h = (h - top_pad - bot_pad).max(2.0);
                    let base_y = bounds.top() + px(h - bot_pad);

                    // Faint top ceiling hairline
                    let mut rule = PathBuilder::stroke(px(1.0));
                    rule.move_to(point(bounds.left(), bounds.top() + px(top_pad)));
                    rule.line_to(point(bounds.right(), bounds.top() + px(top_pad)));
                    if let Ok(path) = rule.build() {
                        window.paint_path(path, color.opacity(0.16));
                    }

                    // Faint bottom baseline
                    let mut base = PathBuilder::stroke(px(1.0));
                    base.move_to(point(bounds.left(), base_y));
                    base.line_to(point(bounds.right(), base_y));
                    if let Ok(path) = base.build() {
                        window.paint_path(path, color.opacity(0.22));
                    }

                    if points.len() < 2 || peak <= 0.0 {
                        return;
                    }

                    let to_pt = |(xf, yf): &(f32, f32)| {
                        point(
                            bounds.left() + px(*xf * w),
                            bounds.top() + px(top_pad + (1.0 - *yf) * usable_h),
                        )
                    };

                    // Soft translucent area under polyline
                    let mut area = PathBuilder::fill();
                    let first = to_pt(&points[0]);
                    area.move_to(point(first.x, base_y));
                    area.line_to(first);
                    for p in &points[1..] {
                        area.line_to(to_pt(p));
                    }
                    let last = to_pt(points.last().unwrap());
                    area.line_to(point(last.x, base_y));
                    area.close();
                    if let Ok(path) = area.build() {
                        window.paint_path(path, color.opacity(0.16));
                    }

                    // Crisp 1.6 px vector stroke
                    let mut line = PathBuilder::stroke(px(1.6));
                    line.move_to(first);
                    for p in &points[1..] {
                        line.line_to(to_pt(p));
                    }
                    if let Ok(path) = line.build() {
                        window.paint_path(path, color.opacity(0.95));
                    }

                    // Tip highlight dot on latest sample
                    let tip = Bounds::new(
                        point(last.x - px(2.5), last.y - px(2.5)),
                        size(px(5.), px(5.)),
                    );
                    window.paint_quad(fill(tip, color).corner_radii(px(2.5)));
                },
            )
            .size_full(),
        )
}

trait BgHelper: Sized {
    fn when_background(self, active: bool, fill: gpui_kit::Background) -> Self;
}

impl BgHelper for Div {
    fn when_background(self, active: bool, fill: gpui_kit::Background) -> Self {
        if active {
            self.bg(fill)
        } else {
            self
        }
    }
}

#[cfg(test)]
mod tests {
    use super::normalize_series;

    #[test]
    fn empty_or_zero_series_yields_safe_flat_points() {
        let (empty, peak0) = normalize_series(&[]);
        assert!(empty.is_empty());
        assert_eq!(peak0, 0.0);

        let (zeros, peak1) = normalize_series(&[0.0, 0.0, -3.0]);
        assert_eq!(peak1, 0.0);
        assert_eq!(zeros, vec![(0.0, 0.0), (0.5, 0.0), (1.0, 0.0)]);
    }

    #[test]
    fn non_zero_samples_normalize_relative_to_peak() {
        let (pts, peak) = normalize_series(&[25.0, 100.0, 50.0]);
        assert_eq!(peak, 100.0);
        assert_eq!(pts[0], (0.0, 0.25));
        assert_eq!(pts[1], (0.5, 1.0));
        assert_eq!(pts[2], (1.0, 0.5));
    }
}
