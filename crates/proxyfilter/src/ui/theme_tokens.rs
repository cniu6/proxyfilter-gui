//! Compile-time design tokens for light/dark palettes, Fluent glass layers, and motion timings.
use gpui_kit::{Hsla, Rgba};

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
}

const DEFAULT_TOKENS: ThemeTokens = ThemeTokens::defaults();

pub(super) fn active() -> &'static ThemeTokens {
    &DEFAULT_TOKENS
}
