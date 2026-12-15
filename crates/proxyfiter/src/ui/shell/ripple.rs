//! Theme-change reveal. The interface is already in the new theme underneath;
//! a snapshot of the old look covers everything outside an accelerating circle
//! that grows from the clicked switch. The circle edge therefore shows the old
//! interface on one side and the live new interface on the other, and the
//! overlay disappears without ever having shown a flat fill.
use crate::ui::{tokens, Ripple};
use gpui_kit::*;
use std::time::Duration;

/// Height of one horizontal slice in device pixels. Each slice is clipped to
/// the exact chord of the circle at its centre, which approximates the circle
/// with pixel-grid precision and needs no per-frame image allocation.
const SLICE_DEVICE_PX: f32 = 2.;

/// Rectangles `[x0, y0, x1, y1]` in logical pixels that together cover the
/// whole `width x height` area except the circle at `(cx, cy)`.
/// Every edge lies on a device-pixel boundary, so neighbouring slices never
/// leave a seam or overlap.
pub(super) fn outside_pieces(
    width: f32,
    height: f32,
    cx: f32,
    cy: f32,
    radius: f32,
    scale: f32,
) -> Vec<[f32; 4]> {
    fn push(out: &mut Vec<[f32; 4]>, scale: f32, x0: f32, y0: f32, x1: f32, y1: f32) {
        if x1 > x0 && y1 > y0 {
            out.push([x0 / scale, y0 / scale, x1 / scale, y1 / scale]);
        }
    }
    let scale = scale.max(0.5);
    let (w, h) = ((width * scale).round(), (height * scale).round());
    let mut out = Vec::new();
    if w <= 0. || h <= 0. {
        return out;
    }
    let (cx, cy, r) = (cx * scale, cy * scale, radius * scale);
    if r <= 0. {
        push(&mut out, scale, 0., 0., w, h);
        return out;
    }
    let top = (cy - r).floor().clamp(0., h);
    let bottom = (cy + r).ceil().clamp(0., h);
    push(&mut out, scale, 0., 0., w, top);
    push(&mut out, scale, 0., bottom, w, h);
    let mut y = top;
    while y < bottom {
        let next = (y + SLICE_DEVICE_PX).min(bottom);
        let dy = (y + next) * 0.5 - cy;
        if dy.abs() < r {
            let half = (r * r - dy * dy).sqrt();
            push(
                &mut out,
                scale,
                0.,
                y,
                (cx - half).round().clamp(0., w),
                next,
            );
            push(
                &mut out,
                scale,
                (cx + half).round().clamp(0., w),
                y,
                w,
                next,
            );
        } else {
            push(&mut out, scale, 0., y, w, next);
        }
        y = next;
    }
    out
}

/// Full-window overlay for one theme change.
pub(super) fn ripple_view(ripple: &Ripple) -> impl IntoElement {
    let image = ripple.snapshot.clone();
    let origin = ripple.origin;
    let max_radius = ripple.max_radius;
    div()
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .overflow_hidden()
        .with_animation(
            ("theme-ripple", ripple.epoch),
            Animation::new(Duration::from_millis(tokens::theme_ripple_ms()))
                // Accelerating, not eased out: the wave speeds up as it spreads.
                .with_easing(|delta| delta * delta),
            move |layer, delta| {
                let radius = max_radius * delta;
                let image = image.clone();
                layer.child(
                    canvas(
                        |_, _, _| (),
                        move |bounds, _, window, _| {
                            if radius >= max_radius {
                                return;
                            }
                            let scale = window.scale_factor();
                            let (width, height) =
                                (f32::from(bounds.size.width), f32::from(bounds.size.height));
                            let (ox, oy) = (f32::from(bounds.origin.x), f32::from(bounds.origin.y));
                            let (cx, cy) = (f32::from(origin.x), f32::from(origin.y));
                            for [x0, y0, x1, y1] in
                                outside_pieces(width, height, cx, cy, radius, scale)
                            {
                                let piece = Bounds::from_corners(
                                    point(px(ox + x0), px(oy + y0)),
                                    point(px(ox + x1), px(oy + y1)),
                                );
                                window.with_content_mask(
                                    Some(ContentMask { bounds: piece }),
                                    |window| {
                                        let _ = window.paint_image(
                                            bounds,
                                            bounds,
                                            Corners::default(),
                                            image.clone(),
                                            0,
                                            false,
                                        );
                                    },
                                );
                            }
                        },
                    )
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full(),
                )
            },
        )
}

#[cfg(test)]
mod tests {
    use super::outside_pieces;

    fn hits(pieces: &[[f32; 4]], x: f32, y: f32) -> usize {
        pieces
            .iter()
            .filter(|[x0, y0, x1, y1]| x >= *x0 && x < *x1 && y >= *y0 && y < *y1)
            .count()
    }

    #[test]
    fn pieces_cover_everything_outside_the_circle_exactly_once_and_nothing_inside() {
        let (width, height, cx, cy, radius) = (300., 200., 120., 80., 70.);
        for scale in [1.0_f32, 1.25, 1.5, 2.0] {
            let pieces = outside_pieces(width, height, cx, cy, radius, scale);
            let (w_d, h_d) = ((width * scale) as i32, (height * scale) as i32);
            for j in 0..h_d {
                for i in 0..w_d {
                    let (x, y) = ((i as f32 + 0.5) / scale, (j as f32 + 0.5) / scale);
                    let dist_d = ((x - cx).powi(2) + (y - cy).powi(2)).sqrt() * scale;
                    let edge = radius * scale;
                    let count = hits(&pieces, x, y);
                    if dist_d < edge - 2.5 {
                        assert_eq!(count, 0, "inside at {i},{j} scale {scale}");
                    } else if dist_d > edge + 2.5 {
                        assert_eq!(count, 1, "outside at {i},{j} scale {scale}");
                    }
                }
            }
        }
    }

    #[test]
    fn empty_and_full_circles_degrade_to_whole_window_or_nothing() {
        assert_eq!(
            outside_pieces(100., 50., 10., 10., 0., 1.),
            vec![[0., 0., 100., 50.]]
        );
        assert!(outside_pieces(100., 50., 50., 25., 500., 1.).is_empty());
        assert!(outside_pieces(0., 0., 0., 0., 10., 1.).is_empty());
    }

    #[test]
    fn piece_edges_sit_on_device_pixel_boundaries() {
        let scale = 1.25_f32;
        for [x0, y0, x1, y1] in outside_pieces(300., 200., 150., 100., 60., scale) {
            for edge in [x0, y0, x1, y1] {
                let device = edge * scale;
                assert!((device - device.round()).abs() < 1e-3, "{edge} not on grid");
            }
        }
    }
}
