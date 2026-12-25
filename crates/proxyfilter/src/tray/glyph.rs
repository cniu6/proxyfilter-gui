//! Procedural tray glyph shared by every platform tray: an anti-aliased
//! squircle tile with the routing prism and a live status dot, rendered once
//! per size/status pair so DPI and engine changes stay cheap.
use super::TrayStatus;

fn dist_to_segment(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
    let vx = bx - ax;
    let vy = by - ay;
    let wx = px - ax;
    let wy = py - ay;
    let len_sq = vx * vx + vy * vy;
    let t = if len_sq > 1e-6 {
        ((wx * vx + wy * vy) / len_sq).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (px - (ax + t * vx)).hypot(py - (ay + t * vy))
}

fn rounded_box_sdf(px: f32, py: f32, half: f32, r: f32) -> f32 {
    let qx = (px - 0.5).abs() - half + r;
    let qy = (py - 0.5).abs() - half + r;
    qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - r
}

fn blend(dst: [f32; 4], src: [f32; 4], coverage: f32) -> [f32; 4] {
    let sa = (src[3] * coverage).clamp(0.0, 1.0);
    if sa <= 0.001 {
        return dst;
    }
    let inv = 1.0 - sa;
    [
        src[0] * sa + dst[0] * inv,
        src[1] * sa + dst[1] * inv,
        src[2] * sa + dst[2] * inv,
        (sa + dst[3] * inv).clamp(0.0, 1.0),
    ]
}

/// Supersampled RGBA8 bitmap, `size` × `size`, row-major. Callers clamp the
/// size themselves when the platform imposes one. The tile follows the system
/// theme: `dark` renders the dark tile for a dark taskbar / menu bar.
#[cfg(test)]
pub(crate) fn render(size: usize, status: TrayStatus) -> Vec<u8> {
    render_tone(size, status, true)
}

pub(crate) fn render_tone(size: usize, status: TrayStatus, dark: bool) -> Vec<u8> {
    let ss: usize = 3;
    let aa = 1.1 / (size as f32);
    let mut rgba = vec![0u8; size * size * 4];

    let status_color = match status {
        TrayStatus::Running => [79. / 255., 209. / 255., 139. / 255., 1.0],
        TrayStatus::Degraded => [1.0, 106. / 255., 92. / 255., 1.0],
        TrayStatus::Idle => [142. / 255., 146. / 255., 160. / 255., 1.0],
    };

    let samples = (ss * ss) as f32;
    for y in 0..size {
        for x in 0..size {
            let mut acc = [0.0f32; 4];
            for sy in 0..ss {
                for sx in 0..ss {
                    let u = (x as f32 + (sx as f32 + 0.5) / ss as f32) / size as f32;
                    let v = (y as f32 + (sy as f32 + 0.5) / ss as f32) / size as f32;

                    // Squircle base tile
                    let sd_tile = rounded_box_sdf(u, v, 0.45, 0.11);
                    let tile_cov = ((aa * 0.5 - sd_tile) / aa).clamp(0.0, 1.0);
                    let grad = v.clamp(0.0, 1.0);
                    let mut col = if !dark {
                        [
                            (232.0 * (1.0 - grad) + 209.0 * grad) / 255.0,
                            (235.0 * (1.0 - grad) + 213.0 * grad) / 255.0,
                            (240.0 * (1.0 - grad) + 220.0 * grad) / 255.0,
                            1.0,
                        ]
                    } else {
                        [
                            (44.0 * (1.0 - grad) + 21.0 * grad) / 255.0,
                            (50.0 * (1.0 - grad) + 24.0 * grad) / 255.0,
                            (59.0 * (1.0 - grad) + 30.0 * grad) / 255.0,
                            1.0,
                        ]
                    };
                    // Crisp inner rim highlight
                    let rim_band = 1.0 - ((sd_tile + 0.025).abs() / (aa * 1.1)).clamp(0.0, 1.0);
                    if !dark {
                        col = blend(col, [0.0, 0.0, 0.0, 0.14], rim_band);
                    } else {
                        col = blend(col, [1.0, 1.0, 1.0, 0.24], rim_band);
                    }
                    let mut px_col = [col[0], col[1], col[2], tile_cov];

                    // Routing branches: upper proxy cyan (#4cc2ff), lower direct teal (#45c8b4), stem (#f1f2f6)
                    let r_line = 0.058;
                    let d_proxy = dist_to_segment(u, v, 0.44, 0.50, 0.60, 0.30)
                        .min(dist_to_segment(u, v, 0.60, 0.30, 0.78, 0.30));
                    let cov_p = ((r_line + aa * 0.5 - d_proxy) / aa).clamp(0.0, 1.0);
                    px_col = blend(
                        px_col,
                        [76. / 255., 194. / 255., 1.0, 1.0],
                        cov_p * tile_cov,
                    );

                    let d_direct = dist_to_segment(u, v, 0.44, 0.50, 0.60, 0.70)
                        .min(dist_to_segment(u, v, 0.60, 0.70, 0.78, 0.70));
                    let cov_d = ((r_line + aa * 0.5 - d_direct) / aa).clamp(0.0, 1.0);
                    px_col = blend(
                        px_col,
                        [69. / 255., 200. / 255., 180. / 255., 1.0],
                        cov_d * tile_cov,
                    );

                    let d_stem = dist_to_segment(u, v, 0.24, 0.50, 0.44, 0.50);
                    let cov_s = ((r_line + aa * 0.5 - d_stem) / aa).clamp(0.0, 1.0);
                    let stem_rgb = if !dark {
                        [60. / 255., 66. / 255., 80. / 255., 1.0]
                    } else {
                        [241. / 255., 242. / 255., 246. / 255., 1.0]
                    };
                    px_col = blend(px_col, stem_rgb, cov_s * tile_cov);

                    // Endpoint dots
                    let d_end_p = (u - 0.78).hypot(v - 0.30) - 0.085;
                    px_col = blend(
                        px_col,
                        [76. / 255., 194. / 255., 1.0, 1.0],
                        ((aa * 0.5 - d_end_p) / aa).clamp(0.0, 1.0) * tile_cov,
                    );
                    let d_hub = (u - 0.44).hypot(v - 0.50) - 0.082;
                    px_col = blend(
                        px_col,
                        [76. / 255., 194. / 255., 1.0, 1.0],
                        ((aa * 0.5 - d_hub) / aa).clamp(0.0, 1.0) * tile_cov,
                    );

                    // Bottom-right live status indicator dot with halo cutout
                    let d_badge = (u - 0.80).hypot(v - 0.80);
                    let halo_cov = ((0.18 + aa * 0.5 - d_badge) / aa).clamp(0.0, 1.0);
                    let halo_rgb = if !dark {
                        [247. / 255., 248. / 255., 250. / 255., 1.0]
                    } else {
                        [21. / 255., 24. / 255., 30. / 255., 1.0]
                    };
                    px_col = blend(px_col, halo_rgb, halo_cov);
                    let dot_cov = ((0.125 + aa * 0.5 - d_badge) / aa).clamp(0.0, 1.0);
                    px_col = blend(px_col, status_color, dot_cov);

                    acc[0] += px_col[0];
                    acc[1] += px_col[1];
                    acc[2] += px_col[2];
                    acc[3] += px_col[3];
                }
            }
            let r = ((acc[0] / samples) * 255.0).round().clamp(0.0, 255.0) as u8;
            let g = ((acc[1] / samples) * 255.0).round().clamp(0.0, 255.0) as u8;
            let b = ((acc[2] / samples) * 255.0).round().clamp(0.0, 255.0) as u8;
            let a = ((acc[3] / samples) * 255.0).round().clamp(0.0, 255.0) as u8;
            let idx = (y * size + x) * 4;
            rgba[idx] = r;
            rgba[idx + 1] = g;
            rgba[idx + 2] = b;
            rgba[idx + 3] = a;
        }
    }
    rgba
}

#[cfg(test)]
mod tests {
    use super::{render, TrayStatus};

    #[test]
    fn tile_tone_flips_bitmap_at_fixed_status() {
        let size = 24usize;
        for status in [TrayStatus::Running, TrayStatus::Idle, TrayStatus::Degraded] {
            let dark = super::render_tone(size, status, true);
            let light = super::render_tone(size, status, false);
            assert_ne!(dark, light, "tone flip must redraw the bitmap");
            // The status dot survives both tones: a pixel inside the badge
            // keeps the status color (bottom-right area).
            let dot = |rgba: &Vec<u8>| {
                let x = (size as f32 * 0.80) as usize;
                let y = (size as f32 * 0.80) as usize;
                let i = (y * size + x) * 4;
                (rgba[i], rgba[i + 1], rgba[i + 2])
            };
            assert_eq!(dot(&dark), dot(&light), "status color is tone-invariant");
        }
    }

    #[test]
    fn tile_follows_the_system_theme() {
        let size = 32usize;
        // A pixel of bare tile, left of and above the routing lines.
        let tile = |dark: bool| {
            let rgba = super::render_tone(size, TrayStatus::Idle, dark);
            let i = (8 * size + 8) * 4;
            rgba[i..i + 3].iter().map(|c| u32::from(*c)).sum::<u32>() / 3
        };
        assert!(tile(true) < 80, "dark system gets a dark tile");
        assert!(tile(false) > 180, "light system gets a light tile");
    }

    #[test]
    fn glyph_is_opaque_inside_and_clear_outside() {
        for status in [TrayStatus::Running, TrayStatus::Idle, TrayStatus::Degraded] {
            let size = 24usize;
            let rgba = render(size, status);
            assert_eq!(rgba.len(), size * size * 4);
            let at = |x: usize, y: usize| rgba[(y * size + x) * 4 + 3];
            assert_eq!(at(0, 0), 0, "corners stay transparent");
            assert!(at(size / 2, size / 2) > 200, "center is drawn");
        }
    }

    #[test]
    fn status_dot_changes_with_engine_state() {
        let size = 24usize;
        let px = |rgba: &[u8]| {
            let x = (0.80 * size as f32) as usize;
            let y = (0.80 * size as f32) as usize;
            let i = (y * size + x) * 4;
            (rgba[i], rgba[i + 1], rgba[i + 2])
        };
        let running = px(&render(size, TrayStatus::Running));
        let degraded = px(&render(size, TrayStatus::Degraded));
        assert!(running.1 > running.0, "running dot is green-dominant");
        assert!(degraded.0 > degraded.1, "degraded dot is red-dominant");
    }
}
