//! Semantic colors for native GPUI controls and desktop surfaces.
use super::tokens::{CARD_RADIUS, ROW_RADIUS};
use gpui_kit::{component::theme::Theme, rgb, App, Hsla};

struct Palette {
    canvas: u32,
    sidebar: u32,
    panel: u32,
    raised: u32,
    line: u32,
    input: u32,
    text: u32,
    detail: u32,
    selected: u32,
    selected_text: u32,
    link: u32,
    teal: u32,
    error: u32,
    warning: u32,
    success: u32,
}

const DARK: Palette = Palette {
    canvas: 0x0e1622,
    sidebar: 0x111c2a,
    panel: 0x172334,
    raised: 0x1d2b3f,
    line: 0x2b3b51,
    input: 0x475d78,
    text: 0xe7eef8,
    detail: 0xa6b6cc,
    selected: 0x244370,
    selected_text: 0x9bc4ff,
    link: 0x86b6ff,
    teal: 0x56d3b8,
    error: 0xff9f9f,
    warning: 0xf7c477,
    success: 0x65dca6,
};

const LIGHT: Palette = Palette {
    canvas: 0xf2f5fa,
    sidebar: 0xeaf0f7,
    panel: 0xffffff,
    raised: 0xf5f8fc,
    line: 0xd8e1ec,
    input: 0x98abc4,
    text: 0x142237,
    detail: 0x52647c,
    selected: 0xd9e7ff,
    selected_text: 0x16459a,
    link: 0x1f57bc,
    teal: 0x076c5e,
    error: 0xb42332,
    warning: 0x915400,
    success: 0x13704d,
};

const PRIMARY: u32 = 0x2563eb;
const PRIMARY_HOVER: u32 = 0x1d54d2;
const PRIMARY_ACTIVE: u32 = 0x1847ae;
const DANGER: u32 = 0xb42332;
const DANGER_HOVER: u32 = 0x92222e;
const DANGER_ACTIVE: u32 = 0x791a25;
const ON_SOLID: u32 = 0xffffff;

fn color(value: u32) -> Hsla {
    rgb(value).into()
}

/// A mode change reloads the kit's defaults. Override them once afterwards,
/// outside rendering, so controls, focus rings and cards share the same theme.
pub(super) fn apply(cx: &mut App) {
    Theme::update(cx, |theme| {
        let p = if theme.is_dark() { DARK } else { LIGHT };
        theme.radius = ROW_RADIUS;
        theme.radius_lg = CARD_RADIUS;
        theme.shadow = false;
        theme.focus_ring = true;
        let c = &mut theme.colors;
        c.background = color(p.canvas);
        c.foreground = color(p.text);
        c.border = color(p.line);
        c.input = color(p.input);
        c.muted = color(p.raised);
        c.muted_foreground = color(p.detail);
        c.secondary = color(p.panel);
        c.secondary_foreground = c.foreground;
        c.secondary_hover = c.muted;
        c.secondary_active = color(p.selected);
        c.sidebar = color(p.sidebar);
        c.sidebar_foreground = c.foreground;
        c.sidebar_border = c.border;
        c.sidebar_accent = c.secondary_active;
        c.sidebar_accent_foreground = color(p.selected_text);
        c.primary = color(PRIMARY);
        c.primary_foreground = color(ON_SOLID);
        c.primary_hover = color(PRIMARY_HOVER);
        c.primary_active = color(PRIMARY_ACTIVE);
        c.button_primary = c.primary;
        c.button_primary_foreground = c.primary_foreground;
        c.button_primary_hover = c.primary_hover;
        c.button_primary_active = c.primary_active;
        // Buttons have their own tokens; alert text is not a suitable fill.
        c.button_danger = color(DANGER);
        c.button_danger_foreground = color(ON_SOLID);
        c.button_danger_hover = color(DANGER_HOVER);
        c.button_danger_active = color(DANGER_ACTIVE);
        c.accent = c.secondary_active;
        c.accent_foreground = c.foreground;
        c.button = c.secondary;
        c.button_foreground = c.foreground;
        c.button_hover = c.secondary_hover;
        c.button_active = c.secondary_active;
        c.link = color(p.link);
        c.ring = c.link;
        c.caret = c.link;
        c.progress_bar = c.link;
        c.chart_1 = c.link;
        c.chart_2 = color(p.teal);
        c.chart_grid = c.border;
        c.danger = color(p.error);
        c.success = color(p.success);
        c.warning = color(p.warning);
    });
}

#[cfg(test)]
mod tests {
    use super::{
        DANGER, DANGER_ACTIVE, DANGER_HOVER, DARK, LIGHT, ON_SOLID, PRIMARY, PRIMARY_ACTIVE,
        PRIMARY_HOVER,
    };

    fn luminance(rgb: u32) -> f64 {
        let linear = |offset: u32| {
            let v = f64::from((rgb >> offset) & 255) / 255.;
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(16) + 0.7152 * linear(8) + 0.0722 * linear(0)
    }

    fn check_text(fg: u32, bg: u32) {
        let (a, b) = (luminance(fg), luminance(bg));
        let contrast = (a.max(b) + 0.05) / (a.min(b) + 0.05);
        assert!(contrast >= 4.5, "{fg:06x} on {bg:06x}: {contrast}");
    }

    #[test]
    fn destructive_and_primary_actions_stay_legible_when_pressed() {
        for bg in [
            PRIMARY,
            PRIMARY_HOVER,
            PRIMARY_ACTIVE,
            DANGER,
            DANGER_HOVER,
            DANGER_ACTIVE,
        ] {
            check_text(ON_SOLID, bg);
        }
    }

    #[test]
    fn small_text_has_contrast_on_both_desktop_palettes() {
        for p in [LIGHT, DARK] {
            check_text(p.selected_text, p.selected);
            for bg in [p.sidebar, p.canvas, p.panel, p.raised] {
                for fg in [p.text, p.detail, p.link, p.error, p.warning, p.success] {
                    check_text(fg, bg);
                }
            }
        }
    }
}
