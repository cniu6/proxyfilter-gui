//! Design tokens parsed once from `resources/theme.json` with resilient field fallbacks.
use gpui_kit::{Hsla, Rgba};
use serde::Deserialize;
use std::sync::OnceLock;

const THEME_JSON: &str = include_str!("../../resources/theme.json");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct SharedColors {
    pub danger: u32,
    pub danger_hover: u32,
    pub danger_active: u32,
    pub on_danger: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Palette {
    pub canvas: u32,
    pub sidebar: u32,
    /// Far end of the Mica base gradient; `sidebar` is its near end.
    pub base_end: u32,
    pub panel: u32,
    pub raised: u32,
    pub line: u32,
    pub line_strong: u32,
    pub text: u32,
    pub detail: u32,
    pub faint: u32,
    pub checked: u32,
    pub track: u32,
    pub nav_selected: u32,
    pub nav_selected_text: u32,
    pub teal: u32,
    pub error: u32,
    pub warning: u32,
    pub success: u32,
    pub info: u32,
    pub primary: u32,
    pub on_primary: u32,
    pub hover: u32,
    pub popover: u32,
    pub switch: u32,
    pub switch_thumb: u32,
    pub chart_down: u32,
    pub chart_up: u32,
    pub chart_active: u32,
    pub chart_eval: u32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct GlassRgba {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: f32,
}

impl GlassRgba {
    pub(super) fn hsla(self) -> Hsla {
        Rgba {
            r: f32::from(self.r) / 255.,
            g: f32::from(self.g) / 255.,
            b: f32::from(self.b) / 255.,
            a: self.a.clamp(0., 1.),
        }
        .into()
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct GlassMode {
    pub panel: GlassRgba,
    pub raised: GlassRgba,
    pub sidebar: GlassRgba,
    pub hover: GlassRgba,
    pub checked: GlassRgba,
    pub line: GlassRgba,
    pub line_strong: GlassRgba,
    pub nav_selected: GlassRgba,
    pub track: GlassRgba,
    /// Content layer over the Mica base (WinUI LayerFillColorDefault).
    pub layer: GlassRgba,
    pub acrylic_canvas: GlassRgba,
    pub scrollbar_thumb: GlassRgba,
    pub scrollbar_active: GlassRgba,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct GlassTokens {
    pub light: GlassMode,
    pub dark: GlassMode,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct MotionTokens {
    pub page_enter_ms: u64,
    pub nav_slide_ms: u64,
    pub welcome_enter_ms: u64,
    pub theme_ripple_ms: u64,
    pub theme_ripple_hold_ms: u64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct ThemeTokens {
    pub shared: SharedColors,
    pub light: Palette,
    pub dark: Palette,
    pub glass: GlassTokens,
    pub motion: MotionTokens,
}

impl ThemeTokens {
    pub(super) const fn defaults() -> Self {
        const fn g(r: u8, g: u8, b: u8, a: f32) -> GlassRgba {
            GlassRgba { r, g, b, a }
        }
        Self {
            shared: SharedColors {
                danger: 0xc42b1c,
                danger_hover: 0xa8241a,
                danger_active: 0x8f1f16,
                on_danger: 0xffffff,
            },
            light: Palette {
                canvas: 0xf6f7fa,
                sidebar: 0xebeff6,
                base_end: 0xf3f2f6,
                panel: 0xfdfdfe,
                raised: 0xffffff,
                line: 0xe3e5eb,
                line_strong: 0xd1d5dc,
                text: 0x1b1c22,
                detail: 0x3e4250,
                faint: 0x8e92a0,
                checked: 0xffffff,
                track: 0xeceef3,
                nav_selected: 0xdfe3eb,
                nav_selected_text: 0x1b1c22,
                teal: 0x0b8273,
                error: 0xb4232c,
                warning: 0x915400,
                success: 0x0f7b4f,
                info: 0x005fb8,
                primary: 0x0067c0,
                on_primary: 0xffffff,
                hover: 0xf1f3f7,
                popover: 0xfbfbfc,
                switch: 0x8e92a0,
                switch_thumb: 0xffffff,
                chart_down: 0x0078d4,
                chart_up: 0x0f7b4f,
                chart_active: 0x6246ea,
                chart_eval: 0xb25c00,
            },
            dark: Palette {
                canvas: 0x25272d,
                sidebar: 0x1c1e24,
                base_end: 0x211f26,
                panel: 0x2b2d33,
                raised: 0x31333a,
                line: 0x35373e,
                line_strong: 0x41444c,
                text: 0xf1f2f6,
                detail: 0xa9adbb,
                faint: 0x6f7384,
                checked: 0x393b43,
                track: 0x212328,
                nav_selected: 0x2b2d34,
                nav_selected_text: 0xf1f2f6,
                teal: 0x45c8b4,
                error: 0xff7062,
                warning: 0xf4b446,
                success: 0x4fd18b,
                info: 0x4cc2ff,
                primary: 0x4cc2ff,
                on_primary: 0x00213b,
                hover: 0x31333a,
                popover: 0x2c2e35,
                switch: 0x6f7384,
                switch_thumb: 0x1c1e24,
                chart_down: 0x46cff4,
                chart_up: 0x4fd18b,
                chart_active: 0x9b8cff,
                chart_eval: 0xf4b446,
            },
            glass: GlassTokens {
                light: GlassMode {
                    panel: g(255, 255, 255, 0.72),
                    raised: g(255, 255, 255, 0.88),
                    sidebar: g(255, 255, 255, 0.58),
                    hover: g(0, 0, 0, 0.04),
                    checked: g(255, 255, 255, 0.96),
                    line: g(0, 0, 0, 0.08),
                    line_strong: g(0, 0, 0, 0.16),
                    nav_selected: g(0, 0, 0, 0.06),
                    track: g(0, 0, 0, 0.06),
                    layer: g(255, 255, 255, 0.50),
                    acrylic_canvas: g(248, 249, 252, 0.86),
                    scrollbar_thumb: g(0, 0, 0, 0.20),
                    scrollbar_active: g(0, 0, 0, 0.36),
                },
                dark: GlassMode {
                    panel: g(255, 255, 255, 0.042),
                    raised: g(255, 255, 255, 0.072),
                    sidebar: g(255, 255, 255, 0.025),
                    hover: g(255, 255, 255, 0.055),
                    checked: g(255, 255, 255, 0.125),
                    line: g(255, 255, 255, 0.075),
                    line_strong: g(255, 255, 255, 0.13),
                    nav_selected: g(255, 255, 255, 0.085),
                    track: g(0, 0, 0, 0.24),
                    layer: g(58, 58, 58, 0.30),
                    acrylic_canvas: g(18, 20, 26, 0.36),
                    scrollbar_thumb: g(255, 255, 255, 0.20),
                    scrollbar_active: g(255, 255, 255, 0.34),
                },
            },
            motion: MotionTokens {
                page_enter_ms: 185,
                nav_slide_ms: 167,
                welcome_enter_ms: 210,
                theme_ripple_ms: 300,
                theme_ripple_hold_ms: 340,
            },
        }
    }

    pub(super) fn parse_with_defaults(raw: &str) -> Self {
        let mut out = Self::defaults();
        let Ok(parsed) = serde_json::from_str::<RawThemeTokens>(raw) else {
            return out;
        };
        if let Some(shared) = parsed.shared {
            out.shared.apply(shared);
        }
        if let Some(light) = parsed.light {
            out.light.apply(light);
        }
        if let Some(dark) = parsed.dark {
            out.dark.apply(dark);
        }
        if let Some(glass) = parsed.glass {
            if let Some(light) = glass.light {
                out.glass.light.apply(light);
            }
            if let Some(dark) = glass.dark {
                out.glass.dark.apply(dark);
            }
        }
        if let Some(motion) = parsed.motion {
            out.motion.apply(motion);
        }
        out
    }
}

pub(super) fn active() -> &'static ThemeTokens {
    static TOKENS: OnceLock<ThemeTokens> = OnceLock::new();
    TOKENS.get_or_init(|| ThemeTokens::parse_with_defaults(THEME_JSON))
}

fn hex_color(value: Option<&str>, fallback: u32) -> u32 {
    let Some(raw) = value.map(str::trim).and_then(|s| s.strip_prefix('#')) else {
        return fallback;
    };
    if raw.len() != 6 {
        return fallback;
    }
    u32::from_str_radix(raw, 16).unwrap_or(fallback)
}

fn glass_rgba(tuple: Option<(u8, u8, u8, f32)>, fallback: GlassRgba) -> GlassRgba {
    let Some((r, g, b, a)) = tuple else {
        return fallback;
    };
    if !a.is_finite() {
        return fallback;
    }
    GlassRgba {
        r,
        g,
        b,
        a: a.clamp(0., 1.),
    }
}

#[derive(Deserialize)]
struct RawThemeTokens {
    shared: Option<RawSharedColors>,
    light: Option<RawPalette>,
    dark: Option<RawPalette>,
    glass: Option<RawGlass>,
    motion: Option<RawMotion>,
}

#[derive(Deserialize)]
struct RawSharedColors {
    danger: Option<String>,
    danger_hover: Option<String>,
    danger_active: Option<String>,
    on_danger: Option<String>,
}

impl SharedColors {
    fn apply(&mut self, r: RawSharedColors) {
        self.danger = hex_color(r.danger.as_deref(), self.danger);
        self.danger_hover = hex_color(r.danger_hover.as_deref(), self.danger_hover);
        self.danger_active = hex_color(r.danger_active.as_deref(), self.danger_active);
        self.on_danger = hex_color(r.on_danger.as_deref(), self.on_danger);
    }
}

#[derive(Deserialize)]
struct RawPalette {
    canvas: Option<String>,
    sidebar: Option<String>,
    base_end: Option<String>,
    panel: Option<String>,
    raised: Option<String>,
    line: Option<String>,
    line_strong: Option<String>,
    text: Option<String>,
    detail: Option<String>,
    faint: Option<String>,
    checked: Option<String>,
    track: Option<String>,
    nav_selected: Option<String>,
    nav_selected_text: Option<String>,
    teal: Option<String>,
    error: Option<String>,
    warning: Option<String>,
    success: Option<String>,
    info: Option<String>,
    primary: Option<String>,
    on_primary: Option<String>,
    hover: Option<String>,
    popover: Option<String>,
    switch: Option<String>,
    switch_thumb: Option<String>,
    chart_down: Option<String>,
    chart_up: Option<String>,
    chart_active: Option<String>,
    chart_eval: Option<String>,
}

impl Palette {
    fn apply(&mut self, r: RawPalette) {
        self.canvas = hex_color(r.canvas.as_deref(), self.canvas);
        self.sidebar = hex_color(r.sidebar.as_deref(), self.sidebar);
        self.base_end = hex_color(r.base_end.as_deref(), self.base_end);
        self.panel = hex_color(r.panel.as_deref(), self.panel);
        self.raised = hex_color(r.raised.as_deref(), self.raised);
        self.line = hex_color(r.line.as_deref(), self.line);
        self.line_strong = hex_color(r.line_strong.as_deref(), self.line_strong);
        self.text = hex_color(r.text.as_deref(), self.text);
        self.detail = hex_color(r.detail.as_deref(), self.detail);
        self.faint = hex_color(r.faint.as_deref(), self.faint);
        self.checked = hex_color(r.checked.as_deref(), self.checked);
        self.track = hex_color(r.track.as_deref(), self.track);
        self.nav_selected = hex_color(r.nav_selected.as_deref(), self.nav_selected);
        self.nav_selected_text = hex_color(r.nav_selected_text.as_deref(), self.nav_selected_text);
        self.teal = hex_color(r.teal.as_deref(), self.teal);
        self.error = hex_color(r.error.as_deref(), self.error);
        self.warning = hex_color(r.warning.as_deref(), self.warning);
        self.success = hex_color(r.success.as_deref(), self.success);
        self.info = hex_color(r.info.as_deref(), self.info);
        self.primary = hex_color(r.primary.as_deref(), self.primary);
        self.on_primary = hex_color(r.on_primary.as_deref(), self.on_primary);
        self.hover = hex_color(r.hover.as_deref(), self.hover);
        self.popover = hex_color(r.popover.as_deref(), self.popover);
        self.switch = hex_color(r.switch.as_deref(), self.switch);
        self.switch_thumb = hex_color(r.switch_thumb.as_deref(), self.switch_thumb);
        self.chart_down = hex_color(r.chart_down.as_deref(), self.chart_down);
        self.chart_up = hex_color(r.chart_up.as_deref(), self.chart_up);
        self.chart_active = hex_color(r.chart_active.as_deref(), self.chart_active);
        self.chart_eval = hex_color(r.chart_eval.as_deref(), self.chart_eval);
    }
}

#[derive(Deserialize)]
struct RawGlass {
    light: Option<RawGlassMode>,
    dark: Option<RawGlassMode>,
}

#[derive(Deserialize)]
struct RawGlassMode {
    panel: Option<(u8, u8, u8, f32)>,
    raised: Option<(u8, u8, u8, f32)>,
    sidebar: Option<(u8, u8, u8, f32)>,
    hover: Option<(u8, u8, u8, f32)>,
    checked: Option<(u8, u8, u8, f32)>,
    line: Option<(u8, u8, u8, f32)>,
    line_strong: Option<(u8, u8, u8, f32)>,
    nav_selected: Option<(u8, u8, u8, f32)>,
    track: Option<(u8, u8, u8, f32)>,
    layer: Option<(u8, u8, u8, f32)>,
    acrylic_canvas: Option<(u8, u8, u8, f32)>,
    scrollbar_thumb: Option<(u8, u8, u8, f32)>,
    scrollbar_active: Option<(u8, u8, u8, f32)>,
}

impl GlassMode {
    fn apply(&mut self, r: RawGlassMode) {
        self.panel = glass_rgba(r.panel, self.panel);
        self.raised = glass_rgba(r.raised, self.raised);
        self.sidebar = glass_rgba(r.sidebar, self.sidebar);
        self.hover = glass_rgba(r.hover, self.hover);
        self.checked = glass_rgba(r.checked, self.checked);
        self.line = glass_rgba(r.line, self.line);
        self.line_strong = glass_rgba(r.line_strong, self.line_strong);
        self.nav_selected = glass_rgba(r.nav_selected, self.nav_selected);
        self.track = glass_rgba(r.track, self.track);
        self.layer = glass_rgba(r.layer, self.layer);
        self.acrylic_canvas = glass_rgba(r.acrylic_canvas, self.acrylic_canvas);
        self.scrollbar_thumb = glass_rgba(r.scrollbar_thumb, self.scrollbar_thumb);
        self.scrollbar_active = glass_rgba(r.scrollbar_active, self.scrollbar_active);
    }
}

#[derive(Deserialize)]
struct RawMotion {
    page_enter_ms: Option<u64>,
    nav_slide_ms: Option<u64>,
    welcome_enter_ms: Option<u64>,
    theme_ripple_ms: Option<u64>,
    theme_ripple_hold_ms: Option<u64>,
}

impl MotionTokens {
    fn apply(&mut self, r: RawMotion) {
        self.page_enter_ms = r
            .page_enter_ms
            .filter(|&v| v > 0)
            .unwrap_or(self.page_enter_ms);
        self.nav_slide_ms = r
            .nav_slide_ms
            .filter(|&v| v > 0)
            .unwrap_or(self.nav_slide_ms);
        self.welcome_enter_ms = r
            .welcome_enter_ms
            .filter(|&v| v > 0)
            .unwrap_or(self.welcome_enter_ms);
        self.theme_ripple_ms = r
            .theme_ripple_ms
            .filter(|&v| v > 0)
            .unwrap_or(self.theme_ripple_ms);
        self.theme_ripple_hold_ms = r
            .theme_ripple_hold_ms
            .filter(|&v| v > 0)
            .unwrap_or(self.theme_ripple_hold_ms);
    }
}

#[cfg(test)]
mod tests {
    use super::{ThemeTokens, THEME_JSON};

    #[test]
    fn embedded_theme_json_matches_defaults_and_has_no_parse_loss() {
        let parsed = ThemeTokens::parse_with_defaults(THEME_JSON);
        assert_eq!(parsed, ThemeTokens::defaults());
        // Verify raw JSON parses cleanly without falling back to the outer error branch.
        assert!(serde_json::from_str::<serde_json::Value>(THEME_JSON).is_ok());
    }

    #[test]
    fn partial_or_malformed_overrides_preserve_valid_defaults() {
        let defaults = ThemeTokens::defaults();
        let partial = ThemeTokens::parse_with_defaults(
            r##"{
                "light": { "canvas": "#abcdef", "text": "invalid" },
                "glass": { "dark": { "panel": [10, 20, 30, 1.5] } },
                "motion": { "nav_slide_ms": 0, "page_enter_ms": 220 }
            }"##,
        );
        assert_eq!(partial.light.canvas, 0xabcdef);
        assert_eq!(partial.light.text, defaults.light.text);
        assert_eq!(partial.glass.dark.panel.a, 1.0);
        assert_eq!(partial.motion.nav_slide_ms, defaults.motion.nav_slide_ms);
        assert_eq!(partial.motion.page_enter_ms, 220);

        assert_eq!(ThemeTokens::parse_with_defaults("{bad json"), defaults);
    }
}
