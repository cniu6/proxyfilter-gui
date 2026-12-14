//! Semantic colors for native GPUI controls and desktop surfaces.
//!
//! The palette follows the Windows 11 design tokens the way the reference
//! desktop product (Ray-lea/Argus) drives them: a neutral window surface,
//! cards one step lighter (light mode) or lighter still (dark mode), 1 px
//! strokes, a calm neutral for a selected control, and one accent for the
//! current page. Every kit control — buttons, pills, switches, inputs, menus
//! and popovers — is driven from these values, so the choices on every page
//! share one look instead of drifting apart.
//!
//! The reference layers translucent whites and blacks (`layer`, `stroke`,
//! `control`, …). The window here is opaque, so those layers are pre-mixed
//! into solid colors and the mixing is noted per palette; any value can be
//! re-derived from the comment above it.
use super::accent;
use super::tokens::{CARD_RADIUS, ROW_RADIUS};
use gpui_kit::component::theme::ActiveTheme;
use gpui_kit::{component::theme::Theme, rgb, App, Hsla};

struct Palette {
    canvas: u32,
    sidebar: u32,
    panel: u32,
    raised: u32,
    line: u32,
    line_strong: u32,
    input: u32,
    text: u32,
    detail: u32,
    faint: u32,
    /// A selected control: a raised neutral, as Windows 11 draws segmented
    /// buttons, not a saturated accent fill.
    checked: u32,
    /// The recessed track a segmented control sits in: one step *below* the
    /// card, so the checked option reads as raised.
    track: u32,
    /// The current page in the sidebar keeps one tinted accent for wayfinding.
    nav_selected: u32,
    nav_selected_text: u32,
    link: u32,
    teal: u32,
    error: u32,
    warning: u32,
    success: u32,
    info: u32,
    primary: u32,
    on_primary: u32,
    hover: u32,
    popover: u32,
    switch: u32,
    switch_thumb: u32,
}

// Light: window `#f3f3f3`; cards are white 78% over it (`#fcfcfc`); the
// sidebar sits at white 50% (`#f9f9f9`); strokes are black 7.5% (`#e1e1e1`)
// and 14% (`#d1d1d1`) over the window; hover is black 4% over a card
// (`#f2f2f2`); a segmented track is black 6% over a card (`#ececec`) and the
// checked option is the plain white card, so the selection reads as raised.
const LIGHT: Palette = Palette {
    canvas: 0xf3f3f3,
    sidebar: 0xf9f9f9,
    panel: 0xfcfcfc,
    raised: 0xffffff,
    line: 0xe1e1e1,
    line_strong: 0xd1d1d1,
    input: 0xd1d1d1,
    text: 0x1b1c22,
    detail: 0x5b5f6d,
    faint: 0x8e92a0,
    checked: 0xffffff,
    track: 0xedeeee,
    nav_selected: 0xd6e6f3,
    nav_selected_text: 0x003e6b,
    link: 0x005fb8,
    teal: 0x0b8273,
    error: 0xb4232c,
    warning: 0x915400,
    success: 0x0f7b4f,
    info: 0x005fb8,
    primary: 0x0067c0,
    on_primary: 0xffffff,
    hover: 0xf2f2f2,
    popover: 0xfbfbfb,
    switch: 0x8e92a0,
    switch_thumb: 0xffffff,
};

// Dark: window `#202020`; cards are white 3.5% over it (`#282828`); the
// sidebar is white 3% (`#262626`); strokes are white 7% (`#303030`) and 12%
// (`#3b3b3b`); hover is white 4.5% over a card (`#323232`); a segmented track
// is black over a card (`#212121`) and the checked option is white 12% over a
// card (`#3b3b3b`), so the selection reads as raised.
const DARK: Palette = Palette {
    canvas: 0x202020,
    sidebar: 0x262626,
    panel: 0x282828,
    raised: 0x2d2d2d,
    line: 0x303030,
    line_strong: 0x3b3b3b,
    input: 0x3b3b3b,
    text: 0xf1f2f6,
    detail: 0xa9adbb,
    faint: 0x6f7384,
    checked: 0x3b3b3b,
    track: 0x212121,
    nav_selected: 0x2d3f48,
    nav_selected_text: 0x9adcff,
    link: 0x4cc2ff,
    teal: 0x45c8b4,
    error: 0xff6a5c,
    warning: 0xf4b446,
    success: 0x4fd18b,
    info: 0x4cc2ff,
    primary: 0x4cc2ff,
    on_primary: 0x00213b,
    hover: 0x323232,
    popover: 0x2b2b2b,
    switch: 0x6f7384,
    switch_thumb: 0x202020,
};

/// Windows' own red, as its system danger role: a destructive fill with white
/// text in both modes.
const DANGER: u32 = 0xc42b1c;
const DANGER_HOVER: u32 = 0xa8241a;
const DANGER_ACTIVE: u32 = 0x8f1f16;
const ON_DANGER: u32 = 0xffffff;

fn color(value: u32) -> Hsla {
    rgb(value).into()
}

/// Relative luminance of an opaque sRGB colour, in 0..=1.
fn luminance(value: u32) -> f64 {
    let linear = |offset: u32| {
        let v = f64::from((value >> offset) & 255) / 255.;
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * linear(16) + 0.7152 * linear(8) + 0.0722 * linear(0)
}

/// WCAG contrast ratio between two opaque colours, 1.0..=21.0. Shared with the
/// accent picker, which has to prove every system accent can carry a label.
pub(super) fn contrast_ratio(a: u32, b: u32) -> f64 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// The page canvas for a target mode, used by the theme ripple before the kit reloads its defaults.
pub(super) fn canvas(dark: bool) -> Hsla {
    color(if dark { DARK.canvas } else { LIGHT.canvas })
}

/// The fill of a selected choice — a segmented option, a filter chip or a
/// profile row. The raised surface, one step above its track, as Windows 11
/// draws a checked toggle; never the accent, which would read as a primary
/// action.
pub(super) fn checked(cx: &App) -> Hsla {
    color(if cx.theme().is_dark() {
        DARK.checked
    } else {
        LIGHT.checked
    })
}

/// The recessed track a segmented control sits in: one step below the card, so
/// a checked option reads as raised.
pub(super) fn track(cx: &App) -> Hsla {
    color(if cx.theme().is_dark() {
        DARK.track
    } else {
        LIGHT.track
    })
}

/// The primary fill for the current mode: the user's Windows accent when it can
/// carry a label on this surface, the fixed blue otherwise. Read once per theme
/// application, so a new system accent takes effect on the next theme switch or
/// launch without a message hook for a purely cosmetic value.
fn primary(cx: &App) -> accent::Accent {
    let dark = cx.theme().is_dark();
    let p = if dark { DARK } else { LIGHT };
    accent::system()
        .map(|system| accent::legible(system, dark, p.panel))
        .unwrap_or(accent::Accent {
            fill: p.primary,
            label: p.on_primary,
        })
}

/// Override the kit's defaults once after a mode change, outside rendering, so
/// controls, focus rings, menus and cards share one theme.
pub(super) fn apply(cx: &mut App) {
    let primary = primary(cx);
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
        c.secondary_hover = color(p.hover);
        c.secondary_active = color(p.checked);
        // The sidebar keeps the window surface one step darker than the cards.
        c.sidebar = color(p.sidebar);
        c.sidebar_foreground = c.foreground;
        c.sidebar_border = color(p.line);
        c.sidebar_accent = color(p.nav_selected);
        c.sidebar_accent_foreground = color(p.nav_selected_text);
        c.sidebar_primary = c.sidebar;
        c.sidebar_primary_foreground = c.foreground;
        // Primary actions, links and the focus ring follow the user's Windows
        // accent; the accent picker has already proved the label is legible.
        let accent_fill = color(primary.fill);
        let accent_label = color(primary.label);
        c.primary = accent_fill;
        c.primary_foreground = accent_label;
        c.primary_hover = accent_fill;
        c.primary_active = accent_fill;
        c.button_primary = c.primary;
        c.button_primary_foreground = c.primary_foreground;
        c.button_primary_hover = c.primary_hover;
        c.button_primary_active = c.primary_active;
        // Danger stays Windows red with white text in both modes; the text role
        // is a lighter red so notices remain readable on the card surface.
        c.button_danger = color(DANGER);
        c.button_danger_foreground = color(ON_DANGER);
        c.button_danger_hover = color(DANGER_HOVER);
        c.button_danger_active = color(DANGER_ACTIVE);
        c.danger = color(p.error);
        c.danger_foreground = color(ON_DANGER);
        c.danger_hover = color(DANGER_HOVER);
        c.danger_active = color(DANGER_ACTIVE);
        // `accent` is one role for two kit uses — a hovered menu row and a
        // checked toggle or segmented option. A calm neutral is the only value
        // that reads as "selected" and as "hovered" on the same surface, while
        // being weaker than [`checked`], so a hover never mimics a selection.
        c.accent = color(p.checked);
        c.accent_foreground = c.foreground;
        c.accordion = color(p.raised);
        c.button = c.secondary;
        c.button_foreground = c.foreground;
        c.button_hover = color(p.hover);
        c.button_active = color(p.checked);
        c.button_secondary = c.secondary;
        c.button_secondary_foreground = c.foreground;
        c.button_secondary_hover = color(p.hover);
        c.button_secondary_active = color(p.checked);
        c.link = color(p.link);
        c.link_hover = accent_fill;
        c.link_active = accent_fill;
        c.ring = accent_fill;
        c.caret = accent_fill;
        // Dropdown and menu surface: the reference's `flyout`, opaque so a
        // shadow never darkens it. This is what makes every picker match.
        c.popover = color(p.popover);
        c.popover_foreground = c.foreground;
        c.selection = color(p.checked);
        c.progress_bar = color(p.link);
        c.chart_1 = accent_fill;
        c.chart_2 = color(p.teal);
        c.chart_3 = color(p.warning);
        c.chart_4 = color(p.success);
        c.chart_5 = color(p.error);
        c.chart_grid = c.border;
        c.chart_bullish = color(p.success);
        c.chart_bearish = color(p.error);
        c.success = color(p.success);
        c.success_foreground = color(p.on_primary);
        c.success_hover = color(p.success);
        c.success_active = color(p.success);
        c.warning = color(p.warning);
        c.warning_foreground = color(p.on_primary);
        c.warning_hover = color(p.warning);
        c.warning_active = color(p.warning);
        c.info = color(p.info);
        c.info_foreground = color(p.on_primary);
        c.info_hover = color(p.info);
        c.info_active = color(p.info);
        c.switch = color(p.switch);
        c.switch_thumb = color(p.switch_thumb);
        c.slider_bar = color(p.line_strong);
        c.slider_thumb = accent_fill;
        c.skeleton = color(p.raised);
        c.list = color(p.panel);
        c.list_hover = color(p.hover);
        c.list_active = color(p.checked);
        c.list_active_border = color(p.checked);
        c.list_even = color(p.panel);
        c.list_head = color(p.sidebar);
        c.table = color(p.panel);
        c.table_head = color(p.panel);
        c.table_head_foreground = color(p.detail);
        c.table_hover = color(p.hover);
        c.table_active = color(p.checked);
        c.table_active_border = color(p.checked);
        c.table_even = color(p.panel);
        c.table_row_border = color(p.line);
        c.tab_bar = color(p.sidebar);
        c.tab_bar_segmented = color(p.raised);
        c.tab = color(p.sidebar);
        c.tab_active = color(p.checked);
        c.tab_foreground = color(p.detail);
        c.tab_active_foreground = color(p.text);
        c.title_bar = color(p.sidebar);
        c.title_bar_border = color(p.line);
        c.status_bar = color(p.sidebar);
        c.status_bar_border = color(p.line);
        c.overlay = Hsla {
            a: 0.45,
            ..color(0x000000)
        };
        c.scrollbar = color(p.canvas);
        c.scrollbar_thumb = color(p.faint);
        c.scrollbar_thumb_hover = color(p.detail);
        c.window_border = color(p.line);
        c.group_box = color(p.panel);
        c.group_box_foreground = c.foreground;
        c.description_list_label = color(p.sidebar);
        c.description_list_label_foreground = color(p.detail);
        c.drag_border = accent_fill;
        c.drop_target = color(p.checked);
        c.red = color(p.error);
        c.red_light = color(p.error);
        c.green = color(p.success);
        c.green_light = color(p.success);
        c.blue = accent_fill;
        c.blue_light = accent_fill;
        c.yellow = color(p.warning);
        c.yellow_light = color(p.warning);
        c.magenta = color(p.teal);
        c.magenta_light = color(p.teal);
        c.cyan = color(p.info);
        c.cyan_light = color(p.info);
    });
}

#[cfg(test)]
mod tests {
    use super::{
        color, contrast_ratio, DANGER, DANGER_ACTIVE, DANGER_HOVER, DARK, LIGHT, ON_DANGER,
    };

    fn check_text(fg: u32, bg: u32) {
        let ratio = contrast_ratio(fg, bg);
        assert!(ratio >= 4.5, "{fg:06x} on {bg:06x}: {ratio}");
    }

    #[test]
    fn primary_and_danger_actions_stay_legible_in_both_modes() {
        for p in [LIGHT, DARK] {
            check_text(p.on_primary, p.primary);
            check_text(p.on_primary, p.success);
            check_text(p.on_primary, p.warning);
        }
        for bg in [DANGER, DANGER_HOVER, DANGER_ACTIVE] {
            check_text(ON_DANGER, bg);
        }
    }

    #[test]
    fn small_text_has_contrast_on_both_desktop_palettes() {
        for p in [LIGHT, DARK] {
            check_text(p.nav_selected_text, p.nav_selected);
            check_text(p.text, p.checked);
            check_text(p.text, p.popover);
            check_text(p.detail, p.popover);
            for bg in [p.sidebar, p.canvas, p.panel, p.raised] {
                check_text(p.text, bg);
                check_text(p.detail, bg);
                check_text(p.link, bg);
                check_text(p.error, bg);
                check_text(p.warning, bg);
                check_text(p.success, bg);
            }
        }
    }

    #[test]
    fn every_surface_steps_up_from_the_window_in_both_modes() {
        for p in [LIGHT, DARK] {
            // Cards must differ from the window and from a selected control, or
            // the segmented choices and the cards behind them merge.
            assert_ne!(p.canvas, p.panel);
            assert_ne!(p.panel, p.checked);
            assert_ne!(p.canvas, p.sidebar);
            assert_ne!(p.line, p.line_strong);
        }
    }

    #[test]
    fn the_ripple_canvas_matches_each_palette_and_the_modes_differ() {
        assert_eq!(color(LIGHT.canvas), super::canvas(false));
        assert_eq!(color(DARK.canvas), super::canvas(true));
        // The ripple paints the target canvas, so it must never be the color of
        // the mode being replaced.
        assert_ne!(LIGHT.canvas, DARK.canvas);
        assert_ne!(LIGHT.popover, DARK.popover);
    }
}
