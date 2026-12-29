//! Semantic colors for native GPUI controls and frosted/solid desktop surfaces.
//! Tokens are loaded from `resources/theme.json` via `theme_tokens`.
use super::accent;
use super::appearance;
use super::prefs::AccentChoice;
use super::theme_tokens::{self, GlassMode, Palette};
use super::tokens::{CARD_RADIUS, ROW_RADIUS};
use gpui_kit::base::{ScrollbarMode, ScrollbarMotion, ScrollbarStyles, ScrollbarTheme};
use gpui_kit::component::theme::{ActiveTheme, Theme};
use gpui_kit::{
    linear_color_stop, linear_gradient, px, rgb, transparent_black, App, Background, Hsla,
};
use std::time::Duration;

fn color(value: u32) -> Hsla {
    rgb(value).into()
}

/// The install terminal is dark in both themes, as terminals are.
pub(super) fn terminal_surface() -> Hsla {
    color(0x11151c)
}

pub(super) fn terminal_ink() -> Hsla {
    color(0xd5dbe5)
}

fn palette_pair(dark: bool) -> (Palette, GlassMode) {
    let t = theme_tokens::active();
    if dark {
        (t.dark, t.glass.dark)
    } else {
        (t.light, t.glass.light)
    }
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

/// Mica base under the title bar, sidebar and status bar: clear under real Mica,
/// tinted under Acrylic, and a soft two-stop wash in the solid fallback that stands
/// in for Mica's blurred wallpaper tint.
pub(super) fn window_base(cx: &App) -> Background {
    let dark = cx.theme().is_dark();
    let (p, g) = palette_pair(dark);
    if appearance::acrylic_active() {
        // WinUI Acrylic needs a luminosity frost layer over DWM blur so dark text
        // in Light mode stays crisp even when dark content sits behind the window.
        g.acrylic_canvas.hsla().into()
    } else if appearance::backdrop_active() {
        transparent_black().into()
    } else if super::render_env::low_overhead() {
        // Flat solid fill cuts software-renderer pixel work and improves RDP/VNC compression.
        color(p.sidebar).into()
    } else {
        linear_gradient(
            135.,
            linear_color_stop(color(p.sidebar), 0.),
            linear_color_stop(color(p.base_end), 1.),
        )
    }
}

/// Content layer that holds every page, one step lighter than the Mica base
/// (WinUI LayerFillColorDefault). Translucent over a real backdrop.
pub(super) fn content_layer(cx: &App) -> Hsla {
    let (_, g) = palette_pair(cx.theme().is_dark());
    if appearance::backdrop_active() {
        g.layer.hsla()
    } else {
        cx.theme().background
    }
}

/// Active sidebar pill fill: subtle translucent frosted glass over Mica.
pub(super) fn nav_active_bg(cx: &App) -> Hsla {
    let (p, g) = palette_pair(cx.theme().is_dark());
    if appearance::backdrop_active() {
        g.nav_selected.hsla()
    } else {
        color(p.nav_selected)
    }
}

/// Active sidebar text color: primary ink, as in the WinUI navigation pane.
pub(super) fn nav_active_fg(cx: &App) -> Hsla {
    let dark = cx.theme().is_dark();
    if appearance::backdrop_active() {
        cx.theme().foreground
    } else {
        color(palette_pair(dark).0.nav_selected_text)
    }
}

/// Selected control fill inside segmented tracks, chips and combo pickers.
pub(super) fn checked(cx: &App) -> Hsla {
    let (p, g) = palette_pair(cx.theme().is_dark());
    if appearance::backdrop_active() {
        g.checked.hsla()
    } else {
        color(p.checked)
    }
}

/// Semantic metric colors for Argus-style KPI sparklines and status pills.
#[derive(Clone, Copy)]
pub(super) struct MetricColors {
    pub(super) down: Hsla,
    pub(super) up: Hsla,
    pub(super) active: Hsla,
    pub(super) eval: Hsla,
}

pub(super) fn metric_colors(cx: &App) -> MetricColors {
    let (p, _) = palette_pair(cx.theme().is_dark());
    MetricColors {
        down: color(p.chart_down),
        up: color(p.chart_up),
        active: color(p.chart_active),
        eval: color(p.chart_eval),
    }
}

/// Top hairline sheen inside glass surfaces (subtle luminous top border on dark glass).
pub(super) fn card_top_sheen(cx: &App) -> Hsla {
    if cx.theme().is_dark() {
        Hsla {
            h: 0.,
            s: 0.,
            l: 1.,
            a: if appearance::backdrop_active() {
                0.09
            } else {
                0.05
            },
        }
    } else {
        Hsla {
            h: 0.,
            s: 0.,
            l: 1.,
            a: if appearance::backdrop_active() {
                0.70
            } else {
                0.40
            },
        }
    }
}

/// Soft translucent tint chip matching Argus heat/status cells.
pub(super) fn status_tint(color: Hsla, dark: bool) -> Hsla {
    color.opacity(if dark { 0.11 } else { 0.08 })
}

/// Recessed segmented control track behind [`checked`] options.
pub(super) fn track(cx: &App) -> Hsla {
    let (p, g) = palette_pair(cx.theme().is_dark());
    if appearance::backdrop_active() {
        g.track.hsla()
    } else {
        color(p.track)
    }
}

/// A steady fill for determinate progress on the two panel surfaces.
pub(super) fn progress(cx: &App) -> Hsla {
    if accent::choice() != AccentChoice::Blue {
        return cx.theme().primary;
    }
    let dark = cx.theme().is_dark();
    color(if dark {
        0x309cdd
    } else {
        palette_pair(false).0.primary
    })
}

/// The colour a choice stands for, or `None` for the theme's own blue (also
/// what `System` falls back to when the OS reports no accent).
fn accent_of(choice: AccentChoice, dark: bool) -> Option<u32> {
    match choice {
        AccentChoice::System => accent::system(dark),
        other => accent::preset(other, dark),
    }
}

/// The fill and label colour a choice gives in one mode.
pub(super) fn accent_colors(choice: AccentChoice, dark: bool) -> (Hsla, Hsla) {
    let (p, _) = palette_pair(dark);
    let accent = accent_of(choice, dark).map(|c| accent::legible(c, dark, p.panel));
    let fill = accent.map_or(p.primary, |a| a.fill);
    let label = accent.map_or(p.on_primary, |a| a.label);
    (color(fill), color(label))
}

fn primary(cx: &App) -> accent::Accent {
    let dark = cx.theme().is_dark();
    let (p, _) = palette_pair(dark);
    accent_of(accent::choice(), dark)
        .map(|colour| accent::legible(colour, dark, p.panel))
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
    let tokens = theme_tokens::active();
    let shared = tokens.shared;
    let (p, g) = palette_pair(dark);

    Theme::update(cx, |theme| {
        theme.radius = ROW_RADIUS;
        theme.radius_lg = CARD_RADIUS;
        theme.shadow = false;
        theme.focus_ring = true;
        let c = &mut theme.colors;

        let panel = if glass {
            g.panel.hsla()
        } else {
            color(p.panel)
        };
        let raised = if glass {
            g.raised.hsla()
        } else {
            color(p.raised)
        };
        let sidebar = if glass {
            g.sidebar.hsla()
        } else {
            color(p.sidebar)
        };
        let hover = if glass {
            g.hover.hsla()
        } else {
            color(p.hover)
        };
        let checked_fill = if glass {
            g.checked.hsla()
        } else {
            color(p.checked)
        };
        let line = if glass { g.line.hsla() } else { color(p.line) };
        let line_strong = if glass {
            g.line_strong.hsla()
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
        c.secondary_active = checked_fill;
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
        // Fluent accent buttons lighten on hover and again when pressed, so a
        // primary button reacts like every other control.
        c.primary_hover = accent_fill.opacity(0.9);
        c.primary_active = accent_fill.opacity(0.8);
        c.button_primary = c.primary;
        c.button_primary_foreground = c.primary_foreground;
        c.button_primary_hover = c.primary_hover;
        c.button_primary_active = c.primary_active;

        c.button_danger = color(shared.danger);
        c.button_danger_foreground = color(shared.on_danger);
        c.button_danger_hover = color(shared.danger_hover);
        c.button_danger_active = color(shared.danger_active);
        c.danger = color(p.error);
        c.danger_foreground = color(shared.on_danger);
        c.danger_hover = color(shared.danger_hover);
        c.danger_active = color(shared.danger_active);

        c.accent = checked_fill;
        c.accent_foreground = c.foreground;
        c.accordion = raised;
        c.button = panel;
        c.button_foreground = c.foreground;
        c.button_hover = hover;
        c.button_active = checked_fill;
        c.button_secondary = panel;
        c.button_secondary_foreground = c.foreground;
        c.button_secondary_hover = hover;
        c.button_secondary_active = checked_fill;
        c.link = accent_fill;
        c.link_hover = accent_fill;
        c.link_active = accent_fill;
        c.ring = accent_fill.opacity(if dark { 0.52 } else { 0.62 });
        c.caret = accent_fill;
        c.popover = color(p.popover);
        c.popover_foreground = c.foreground;
        c.selection = accent_fill.opacity(if dark { 0.22 } else { 0.18 });
        c.progress_bar = accent_fill;
        // `chart_2` (direct traffic) is teal, so a green accent would draw
        // proxied and direct traffic alike: the proxy series stays blue then.
        c.chart_1 = if accent::choice() == AccentChoice::Green {
            color(p.primary)
        } else {
            accent_fill
        };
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
        c.list_active = checked_fill;
        c.list_active_border = checked_fill;
        c.list_even = panel;
        c.list_head = sidebar;
        c.table = transparent_black();
        c.table_head = transparent_black();
        c.table_head_foreground = color(p.detail);
        c.table_hover = hover;
        c.table_active = checked_fill;
        c.table_active_border = checked_fill;
        c.table_even = panel;
        c.table_row_border = line;
        c.tab_bar = sidebar;
        c.tab_bar_segmented = raised;
        c.tab = sidebar;
        c.tab_active = checked_fill;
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
        c.drop_target = checked_fill;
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

/// The app's scrollbars snap: no enter, exit or widen animation.
fn scrollbar_motion() -> ScrollbarMotion {
    ScrollbarMotion::default()
        .with_enter(Duration::ZERO)
        .with_exit(Duration::ZERO)
        .with_expand(Duration::ZERO)
}

/// gpui-component rebuilds the Base theme on its own (for one, after it has
/// probed the system font, which runs once `apply` has already returned), and
/// that replaces the styles below with its hover-only scrollbars. Called before
/// every frame to put them back; the motion marks the styles as ours.
pub(super) fn keep_scrollbars(cx: &mut App) {
    let current = cx.global::<gpui_kit::base::Theme>().scrollbar.motion();
    if current != scrollbar_motion() {
        style_scrollbars(Theme::global(cx).is_dark(), cx);
    }
}

/// Thin Windows 11 / Argus scrollbars (4 px -> 6 px thumb on a 10 px clear track).
fn style_scrollbars(dark: bool, cx: &mut App) {
    let (_, g) = palette_pair(dark);
    let normal = g.scrollbar_thumb.hsla();
    let active = g.scrollbar_active.hsla();
    let clear = transparent_black();
    gpui_kit::base::Theme::global_mut(cx).scrollbar = ScrollbarTheme::new()
        .with_mode(ScrollbarMode::Always)
        .with_motion(scrollbar_motion())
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
    use super::super::theme_tokens;
    use super::contrast_ratio;

    fn check_text(fg: u32, bg: u32) {
        let ratio = contrast_ratio(fg, bg);
        assert!(ratio >= 4.5, "{fg:06x} on {bg:06x}: {ratio}");
    }

    #[test]
    fn primary_and_danger_actions_stay_legible_in_both_modes() {
        let tokens = theme_tokens::active();
        for p in [tokens.light, tokens.dark] {
            check_text(p.on_primary, p.primary);
            check_text(p.on_primary, p.success);
            check_text(p.on_primary, p.warning);
        }
        for bg in [
            tokens.shared.danger,
            tokens.shared.danger_hover,
            tokens.shared.danger_active,
        ] {
            check_text(tokens.shared.on_danger, bg);
        }
    }

    #[test]
    fn small_text_has_contrast_on_both_desktop_palettes() {
        let tokens = theme_tokens::active();
        for p in [tokens.light, tokens.dark] {
            check_text(p.nav_selected_text, p.nav_selected);
            check_text(p.text, p.checked);
            check_text(p.text, p.popover);
            check_text(p.detail, p.popover);
            for bg in [p.sidebar, p.base_end, p.canvas, p.panel, p.raised] {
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
        let tokens = theme_tokens::active();
        for p in [tokens.light, tokens.dark] {
            assert_ne!(p.canvas, p.panel);
            assert_ne!(p.panel, p.checked);
            // Without a backdrop the window is one even ground, like WinUI's
            // solid background.
            assert_eq!(p.canvas, p.sidebar);
            assert_eq!(p.sidebar, p.base_end);
            assert_ne!(p.line, p.line_strong);
        }
    }

    #[test]
    fn the_two_modes_use_distinct_canvas_and_popover_tokens() {
        let tokens = theme_tokens::active();
        assert_ne!(tokens.light.canvas, tokens.dark.canvas);
        assert_ne!(tokens.light.popover, tokens.dark.popover);
    }
}
