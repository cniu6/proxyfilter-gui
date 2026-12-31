//! The list of keys, opened with `?`, F1 or from the menus.
use super::ProxyFilterApp;
use crate::i18n::{common, desk as tr};
use crate::ui::components::vertical_rule;
use crate::ui::tokens::{BODY, CAPTION, CARD_RADIUS, SECTION_TITLE};
use crate::ui::widgets::resizable::{self, Spec};
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex,
    kbd::Kbd,
    scroll::ScrollableElement,
    theme::ActiveTheme,
    v_flex, IconName, StyledExt,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

/// Alternatives for one entry: key names as GPUI writes them, or a mouse word.
type Entry = (&'static [&'static str], fn() -> &'static str);

const GLOBAL: &[Entry] = &[
    (&["secondary-1", "secondary-9"], tr::k_pages),
    (&["ctrl-tab", "ctrl-shift-tab"], tr::k_cycle),
    (&["secondary-f", "/"], tr::k_search),
    (&["?", "f1"], tr::k_help),
    (&["ctrl"], tr::k_hold),
    (&["secondary-0"], tr::k_zoom_reset),
    (&["alt-left"], tr::k_back),
    (&["escape"], tr::k_escape),
];
const LISTS: &[Entry] = &[
    (&["up", "down"], tr::k_move),
    (&["shift-up", "shift-down"], tr::k_extend),
    (&["home", "end", "pageup", "pagedown"], tr::k_ends),
    (&["secondary-a"], tr::k_all),
    (&["secondary-c"], tr::k_copy),
    (&["secondary-v"], tr::k_paste_rules),
    (&["space"], tr::k_tick),
    (&["enter"], tr::k_open),
    (&["left", "right"], tr::k_fold),
    (&["ctrl-click", "shift-click"], tr::k_click),
    (&["ctrl-up", "ctrl-down"], tr::k_order),
];

fn chip(name: &'static str, cx: &App) -> AnyElement {
    // A bare modifier and mouse gestures have no keystroke of their own.
    let word = match name {
        "ctrl" => Some("Ctrl".to_owned()),
        "ctrl-click" => Some(format!(
            "{}+{}",
            if crate::core::os_is("macos") {
                "⌘"
            } else {
                "Ctrl"
            },
            tr::click()
        )),
        "shift-click" => Some(format!("Shift+{}", tr::click())),
        "?" | "/" => Some(name.to_owned()),
        _ => None,
    };
    if let Some(word) = word {
        let theme = cx.theme();
        return div()
            .flex_shrink_0()
            .px_1p5()
            .rounded(px(4.))
            .border_1()
            .border_color(theme.border)
            .bg(theme.background)
            .text_size(CAPTION)
            .text_color(theme.muted_foreground)
            .child(word)
            .into_any_element();
    }
    match stroke(name) {
        Some(stroke) => Kbd::new(stroke).outline().into_any_element(),
        None => div().into_any_element(),
    }
}

/// `secondary` is Cmd on macOS and Ctrl elsewhere, as in the key handler.
fn stroke(name: &'static str) -> Option<Keystroke> {
    let Some(key) = name.strip_prefix("secondary-") else {
        return Keystroke::parse(name).ok();
    };
    let mut stroke = Keystroke::parse(key).ok()?;
    if crate::core::os_is("macos") {
        stroke.modifiers.platform = true;
    } else {
        stroke.modifiers.control = true;
    }
    Some(stroke)
}

fn column(title: &'static str, entries: &'static [Entry], cx: &App) -> Div {
    let theme = cx.theme();
    v_flex()
        .flex_1()
        .min_w_0()
        .gap_1()
        .child(
            div()
                .pb_1()
                .text_size(CAPTION)
                .font_medium()
                .text_color(theme.muted_foreground)
                .child(title),
        )
        .children(entries.iter().map(|(keys, what)| {
            h_flex()
                .min_h(px(30.))
                .items_center()
                .justify_between()
                .gap_3()
                .text_size(BODY)
                .child(div().min_w_0().child(what()))
                .child(
                    h_flex()
                        .flex_shrink_0()
                        .gap_1()
                        .children(keys.iter().map(|key| chip(key, cx))),
                )
        }))
}

pub(super) fn render(app: &ProxyFilterApp, cx: &Context<ProxyFilterApp>) -> Option<Stateful<Div>> {
    if !app.desk.shortcuts_open {
        return None;
    }
    let theme = cx.theme();
    let narrow = app.compact;
    let body = if narrow {
        v_flex()
            .gap_4()
            .child(column(tr::k_global(), GLOBAL, cx))
            .child(column(tr::k_lists(), LISTS, cx))
    } else {
        h_flex()
            .items_stretch()
            .gap_5()
            .child(column(tr::k_global(), GLOBAL, cx))
            .child(vertical_rule(cx))
            .child(column(tr::k_lists(), LISTS, cx))
    };
    let spec = Spec {
        key: "shortcuts",
        width: if narrow { 460. } else { 820. },
        height: None,
        share: (0.5, 0.),
        most: (1040., 0.),
        least: (360., 240.),
    };
    let dialog = v_flex()
        .id("shortcuts-card")
        .max_h(relative(0.9))
        .rounded(CARD_RADIUS)
        .bg(theme.popover)
        .border_1()
        .border_color(theme.border)
        .shadow_lg()
        .overflow_hidden()
        .on_mouse_down(MouseButton::Left, super::overlay::keep_focus(cx))
        .child(
            h_flex()
                .flex_shrink_0()
                .items_center()
                .justify_between()
                .px_4()
                .py_3()
                .border_b_1()
                .border_color(theme.border)
                .child(
                    div()
                        .text_size(SECTION_TITLE)
                        .font_semibold()
                        .child(tr::shortcuts()),
                )
                .child(
                    Button::new("shortcuts-close")
                        .ghost()
                        .icon(IconName::Close)
                        .tooltip(common::close())
                        .accessibility_label(common::close())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.desk.shortcuts_open = false;
                            cx.notify();
                        })),
                ),
        )
        .child(
            v_flex()
                .id("shortcuts-body")
                .min_h_0()
                .px_5()
                .pb_5()
                .overflow_y_scrollbar()
                .child(body),
        );
    let dialog = resizable::dialog(app, spec, dialog, cx);
    Some(
        div()
            .id("shortcuts-backdrop")
            .occlude()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(hsla(0., 0., 0., 0.45))
            .when(theme.is_dark(), |s| s.bg(hsla(0., 0., 0., 0.55)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.desk.shortcuts_open = false;
                    cx.notify();
                }),
            )
            .child(dialog),
    )
}

#[cfg(test)]
mod tests {
    use super::{stroke, GLOBAL, LISTS};

    #[test]
    fn every_listed_key_can_be_shown() {
        for (keys, _) in GLOBAL.iter().chain(LISTS) {
            for key in *keys {
                let word = matches!(*key, "ctrl" | "ctrl-click" | "shift-click" | "?" | "/");
                assert!(word || stroke(key).is_some(), "{key}");
            }
        }
    }
}
