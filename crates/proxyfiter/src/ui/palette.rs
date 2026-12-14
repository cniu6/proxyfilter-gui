//! Semantic colors for native GPUI controls and frosted/solid desktop surfaces.
//!
//! When Windows backdrop (Mica / Mica Alt / Acrylic) is enabled, window
//! containers become transparent and cards/sidebars/controls use low-alpha
//! whites (dark mode) or frosted whites (light mode), letting the blurred
//! desktop wallpaper tint flow through the UI like Argus and Windows 11 Settings.
//! When running on a solid fallback window, the pre-mixed solid tokens apply.
use super::accent;
use super::appearance;
use super::tokens::{CARD_RADIUS, ROW_RADIUS};
use gpui_kit::base::{ScrollbarMode, ScrollbarMotion, ScrollbarStyles, ScrollbarTheme};
use gpui_kit::component::theme::{ActiveTheme, Theme};
use gpui_kit::{px, rgb, transparent_black, App, Hsla, Rgba};
use std::time::Duration;

struct Palette {
    canvas: u32,
    sidebar: u32,
    panel: u32,
    raised: u32,
    line: u32,
    line_strong: u32,
    text: u32,
    detail: u32,
    faint: u32,
    checked: u32,
    track: u32,
    nav_selected: u32,
    nav_selected_text: u32,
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

const LIGHT: Palette = Palette {
    canvas: 0xf3f3f3,
    sidebar: 0xf9f9f9,
    panel: 0xfcfcfc,
    raised: 0xffffff,
    line: 0xe1e1e1,
    line_strong: 0xd1d1d1,
    text: 0x1b1c22,
    detail: 0x4b4f5d,
    faint: 0x8e92a0,
    checked: 0xffffff,
    track: 0xedeeee,
    nav_selected: 0xd6e6f3,
    nav_selected_text: 0x003e6b,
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

const DARK: Palette = Palette {
    canvas: 0x202020,
    sidebar: 0x262626,
    panel: 0x282828,
    raised: 0x2d2d2d,
    line: 0x303030,
    line_strong: 0x3b3b3b,
    text: 0xf1f2f6,
    detail: 0xa9adbb,
    faint: 0x6f7384,
    checked: 0x3b3b3b,
    track: 0x212121,
    nav_selected: 0x2d3f48,
    nav_selected_text: 0x9adcff,
    teal: 0x45c8b4,
    error: 0xff6a5c,
    warning: 0xf4b446,
    success: 0x4fd18b,
    info: 0x4cc2ff,
    primary: 0x4cc2ff,
    on_primary: 0x00213b,
    hover: 0x323232,
    popover: 0x282930,
    switch: 0x6f7384,
    switch_thumb: 0x202020,
};

const DANGER: u32 = 0xc42b1c;
const DANGER_HOVER: u32 = 0xa8241a;
const DANGER_ACTIVE: u32 = 0x8f1f16;
const ON_DANGER: u32 = 0xffffff;

fn color(value: u32) -> Hsla {
    rgb(value).into()
}

fn rgba_u8(r: u8, g: u8, b: u8, a: f32) -> Hsla {
    Rgba {
        r: f32::from(r) / 255.,
        g: f32::from(g) / 255.,
        b: f32::from(b) / 255.,
        a,
    }
    .into()
}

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

pub(super) fn contrast_ratio(a: u32, b: u32) -> f64 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// The page canvas for a target mode, used by the theme ripple before the swap.
pub(super) fn canvas(dark: bool) -> Hsla {
    let base = color(if dark { DARK.canvas } else { LIGHT.canvas });
    if appearance::backdrop_active() {
        base.opacity(0.92)
    } else {
        base
    }
}

/// Window shell root background: clear under Mica/Acrylic, solid canvas otherwise.
pub(super) fn window_canvas(cx: &App) -> Hsla {
    if appearance::acrylic_active() {
        // WinUI Acrylic needs a luminosity frost layer over DWM blur so dark text
        // in Light mode stays crisp even when dark content sits behind the window.
        if cx.theme().is_dark() {
            rgba_u8(18, 20, 26, 0.34)
        } else {
            rgba_u8(248, 249, 252, 0.78)
        }
    } else if appearance::backdrop_active() {
        transparent_black()
    } else {
        cx.theme().background
    }
}

/// Active sidebar pill fill: subtle translucent frosted glass over Mica.
pub(super) fn nav_active_bg(cx: &App) -> Hsla {
    let dark = cx.theme().is_dark();
    if appearance::backdrop_active() {
        if dark {
            rgba_u8(255, 255, 255, 0.085)
        } else {
            rgba_u8(0, 0, 0, 0.055)
        }
    } else if dark {
        color(DARK.nav_selected)
    } else {
        color(LIGHT.nav_selected)
    }
}

/// Active sidebar text color: crisp primary ink on glass, accent-tinted on solid fallback.
pub(super) fn nav_active_fg(cx: &App) -> Hsla {
    let dark = cx.theme().is_dark();
    if appearance::backdrop_active() {
        cx.theme().foreground
    } else if dark {
        color(DARK.nav_selected_text)
    } else {
        color(LIGHT.nav_selected_text)
    }
}

/// Selected control fill inside segmented tracks, chips and combo pickers.
pub(super) fn checked(cx: &App) -> Hsla {
    let dark = cx.theme().is_dark();
    if appearance::backdrop_active() {
        if dark {
            rgba_u8(255, 255, 255, 0.13)
        } else {
            rgba_u8(255, 255, 255, 0.96)
        }
    } else {
        color(if dark { DARK.checked } else { LIGHT.checked })
    }
}

/// Recessed segmented control track behind [`checked`] options.
pub(super) fn track(cx: &App) -> Hsla {
    let dark = cx.theme().is_dark();
    if appearance::backdrop_active() {
        if dark {
            rgba_u8(0, 0, 0, 0.24)
        } else {
            rgba_u8(0, 0, 0, 0.055)
        }
    } else {
        color(if dark { DARK.track } else { LIGHT.track })
    }
}

fn primary(cx: &App) -> accent::Accent {
    let dark = cx.theme().is_dark();
    let p = if dark { DARK } else { LIGHT };
    accent::system(dark)
        .map(|system| accent::legible(system, dark, p.panel))
        .unwrap_or(accent::Accent {
            fill: p.primary,
            label: p.on_primary,
        })
}

/// Override the kit defaults once after a mode or backdrop change.
pub(super) fn apply(cx: &mut App) {
    let primary = primary(cx);
    let glass = appearance::backdrop_active();
    let dark = Theme::global(cx).is_dark();
    Theme::update(cx, |theme| {
        let p = if dark { DARK } else { LIGHT };
        theme.radius = ROW_RADIUS;
        theme.radius_lg = CARD_RADIUS;
        theme.shadow = false;
        theme.focus_ring = true;
        let c = &mut theme.colors;

        let panel = if glass {
            if dark {
                rgba_u8(255, 255, 255, 0.045)
            } else {
                rgba_u8(255, 255, 255, 0.64)
            }
        } else {
            color(p.panel)
        };
        let raised = if glass {
            if dark {
                rgba_u8(255, 255, 255, 0.075)
            } else {
                rgba_u8(255, 255, 255, 0.82)
            }
        } else {
            color(p.raised)
        };
        let sidebar = if glass {
            if dark {
                rgba_u8(255, 255, 255, 0.025)
            } else {
                rgba_u8(255, 255, 255, 0.50)
            }
        } else {
            color(p.sidebar)
        };
        let hover = if glass {
            if dark {
                rgba_u8(255, 255, 255, 0.06)
            } else {
                rgba_u8(0, 0, 0, 0.04)
            }
        } else {
            color(p.hover)
        };
        let checked = if glass {
            if dark {
                rgba_u8(255, 255, 255, 0.13)
            } else {
                rgba_u8(255, 255, 255, 0.96)
            }
        } else {
            color(p.checked)
        };
        let line = if glass {
            if dark {
                rgba_u8(255, 255, 255, 0.08)
            } else {
                rgba_u8(0, 0, 0, 0.075)
            }
        } else {
            color(p.line)
        };
        let line_strong = if glass {
            if dark {
                rgba_u8(255, 255, 255, 0.14)
            } else {
                rgba_u8(0, 0, 0, 0.14)
            }
        } else {
            color(p.line_strong)
        };

        // Keep `background` opaque as a safe fallback for popovers, modals & text inputs
        // while `ProductSurface::style` + `window_canvas()` make the outer window glass clear.
        c.background = color(p.canvas);
        c.foreground = color(p.text);
        c.border = line;
        c.input = line_strong;
        c.muted = raised;
        c.muted_foreground = color(p.detail);
        c.secondary = panel;
        c.secondary_foreground = c.foreground;
        c.secondary_hover = hover;
        c.secondary_active = checked;
        c.sidebar = sidebar;
        c.sidebar_foreground = c.foreground;
        c.sidebar_border = line;
        c.sidebar_accent = if glass { hover } else { color(p.nav_selected) };
        c.sidebar_accent_foreground = if glass {
            c.foreground
        } else {
            color(p.nav_selected_text)
        };
        c.sidebar_primary = c.sidebar;
        c.sidebar_primary_foreground = c.foreground;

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

        c.button_danger = color(DANGER);
        c.button_danger_foreground = color(ON_DANGER);
        c.button_danger_hover = color(DANGER_HOVER);
        c.button_danger_active = color(DANGER_ACTIVE);
        c.danger = color(p.error);
        c.danger_foreground = color(ON_DANGER);
        c.danger_hover = color(DANGER_HOVER);
        c.danger_active = color(DANGER_ACTIVE);

        c.accent = checked;
        c.accent_foreground = c.foreground;
        c.accordion = raised;
        c.button = panel;
        c.button_foreground = c.foreground;
        c.button_hover = hover;
        c.button_active = checked;
        c.button_secondary = panel;
        c.button_secondary_foreground = c.foreground;
        c.button_secondary_hover = hover;
        c.button_secondary_active = checked;
        c.link = accent_fill;
        c.link_hover = accent_fill;
        c.link_active = accent_fill;
        c.ring = accent_fill;
        c.caret = accent_fill;
        // High-opacity menu surface so shadows do not darken frosted popovers.
        c.popover = color(p.popover);
        c.popover_foreground = c.foreground;
        c.selection = checked;
        c.progress_bar = accent_fill;
        c.chart_1 = accent_fill;
        c.chart_2 = color(p.teal);
        c.chart_3 = color(p.warning);
        c.chart_4 = color(p.success);
        c.chart_5 = color(p.error);
        c.chart_grid = line;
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
        c.slider_bar = line_strong;
        c.slider_thumb = accent_fill;
        c.skeleton = raised;
        c.list = panel;
        c.list_hover = hover;
        c.list_active = checked;
        c.list_active_border = checked;
        c.list_even = panel;
        c.list_head = sidebar;
        c.table = transparent_black();
        c.table_head = transparent_black();
        c.table_head_foreground = color(p.detail);
        c.table_hover = hover;
        c.table_active = checked;
        c.table_active_border = checked;
        c.table_even = panel;
        c.table_row_border = line;
        c.tab_bar = sidebar;
        c.tab_bar_segmented = raised;
        c.tab = sidebar;
        c.tab_active = checked;
        c.tab_foreground = color(p.detail);
        c.tab_active_foreground = color(p.text);
        c.title_bar = transparent_black();
        c.title_bar_border = line;
        c.status_bar = sidebar;
        c.status_bar_border = line;
        c.overlay = Hsla {
            a: 0.45,
            ..color(0x000000)
        };
        c.scrollbar = transparent_black();
        c.scrollbar_thumb = color(p.faint);
        c.scrollbar_thumb_hover = color(p.detail);
        c.window_border = line;
        c.group_box = panel;
        c.group_box_foreground = c.foreground;
        c.description_list_label = sidebar;
        c.description_list_label_foreground = color(p.detail);
        c.drag_border = accent_fill;
        c.drop_target = checked;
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
    style_scrollbars(dark, cx);
}

/// Thin Windows 11 / Argus scrollbars (4 px -> 6 px thumb on a 10 px clear track).
fn style_scrollbars(dark: bool, cx: &mut App) {
    let normal = if dark {
        rgba_u8(255, 255, 255, 0.22)
    } else {
        rgba_u8(0, 0, 0, 0.20)
    };
    let active = if dark {
        rgba_u8(255, 255, 255, 0.36)
    } else {
        rgba_u8(0, 0, 0, 0.36)
    };
    let clear = transparent_black();
    gpui_kit::base::Theme::global_mut(cx).scrollbar = ScrollbarTheme::new()
        .with_mode(ScrollbarMode::Always)
        .with_motion(
            ScrollbarMotion::default()
                .with_enter(Duration::ZERO)
                .with_exit(Duration::ZERO)
                .with_expand(Duration::ZERO),
        )
        .with_styles(
            ScrollbarStyles::default()
                .track(|t| t.bg(clear).border_color(clear).width(px(10.)))
                .track_hover(|t| t.bg(clear).border_color(clear).width(px(10.)))
                .track_active(|t| t.bg(clear).border_color(clear).width(px(10.)))
                .thumb(|t| {
                    t.bg(normal)
                        .width(px(4.))
                        .inset(px(3.))
                        .radius(px(2.))
                        .min_length(px(18.))
                })
                .thumb_hover(|t| {
                    t.bg(active)
                        .width(px(6.))
                        .inset(px(2.))
                        .radius(px(3.))
                        .min_length(px(18.))
                })
                .thumb_active(|t| {
                    t.bg(active)
                        .width(px(6.))
                        .inset(px(2.))
                        .radius(px(3.))
                        .min_length(px(18.))
                }),
        );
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
                check_text(p.primary, bg);
                check_text(p.error, bg);
                check_text(p.warning, bg);
                check_text(p.success, bg);
            }
        }
    }

    #[test]
    fn every_surface_steps_up_from_the_window_in_both_modes() {
        for p in [LIGHT, DARK] {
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
        assert_ne!(LIGHT.canvas, DARK.canvas);
        assert_ne!(LIGHT.popover, DARK.popover);
    }
}
