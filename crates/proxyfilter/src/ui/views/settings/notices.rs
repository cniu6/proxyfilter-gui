//! The open-source notices dialog: every component that ships and its license
//! text, read from the `THIRD-PARTY-NOTICES.txt` the packages also carry.
use crate::i18n::{common, settings as tr};
use crate::ui::shell::overlay;
use crate::ui::tokens::{BODY, CAPTION, CARD_RADIUS, SECTION_TITLE};
use crate::ui::widgets::control::ControlExt;
use crate::ui::widgets::resizable::{self, Spec};
use crate::ui::{components::hint, ProxyFilterApp};
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex,
    theme::ActiveTheme,
    v_flex, IconName, StyledExt,
};
use gpui_kit::*;
use std::sync::OnceLock;

const NOTICES: &str = include_str!("../../../../../../THIRD-PARTY-NOTICES.txt");
/// Wintun's own license file. Only a build that carries the driver has it; see
/// `build.rs`.
const WINTUN_LICENSE: &str = include_str!(concat!(env!("OUT_DIR"), "/wintun_license.txt"));
const ROW_HEIGHT: f32 = 30.;
const SPEC: Spec = Spec {
    key: "third-party",
    width: 720.,
    height: Some(560.),
    share: (0.6, 0.8),
    most: (1000., 860.),
    least: (360., 320.),
};

/// The open dialog.
#[derive(Default)]
pub(in crate::ui) struct NoticesDialog {
    /// The component whose license is showing; the list when none.
    picked: Option<usize>,
    /// Where the list was, for coming back to it.
    scroll: UniformListScrollHandle,
}

#[derive(Debug)]
struct Component {
    name: &'static str,
    version: &'static str,
    license: &'static str,
    url: &'static str,
    note: &'static str,
    texts: Vec<&'static str>,
}

/// The components in the order the file lists them.
fn catalog() -> &'static [Component] {
    static CATALOG: OnceLock<Vec<Component>> = OnceLock::new();
    CATALOG.get_or_init(|| parse(NOTICES, WINTUN_LICENSE))
}

/// Reads the generator's format: table rows `| name | version | license | url |
/// text ids | note |`, then each license text under `=== [id] ===`.
fn parse(file: &'static str, wintun: &'static str) -> Vec<Component> {
    // Everything before the first text is the table.
    let Some((table, bodies)) = file.split_once("\n=== [") else {
        return Vec::new();
    };
    let texts: std::collections::HashMap<&str, &str> = bodies
        .split("\n=== [")
        .filter_map(|block| {
            let (id, rest) = block.split_once("] ===")?;
            // The first line names the users; the text follows a blank line.
            let (_, text) = rest.split_once("\n\n")?;
            Some((id, text.trim_matches(['\n', '\r'])))
        })
        .collect();
    table
        .lines()
        .filter_map(|line| line.strip_prefix("| "))
        .filter_map(|line| {
            let mut fields = line.trim_end().trim_end_matches('|').split('|');
            let mut next = || fields.next().map(str::trim);
            let (name, version, license) = (next()?, next()?, next()?);
            let (url, ids, note) = (next()?, next()?, next()?);
            let mut found: Vec<_> = ids
                .split_whitespace()
                .filter_map(|id| texts.get(id).copied())
                .collect();
            if found.is_empty() && name == "Wintun" && !wintun.trim().is_empty() {
                found.push(wintun.trim());
            }
            Some(Component {
                name,
                version,
                license,
                url,
                note,
                texts: found,
            })
        })
        .collect()
}

/// Switch between the list and one license. The control that was pressed goes
/// away, so the focus returns to the dialog and Escape keeps working.
fn show(
    app: &mut ProxyFilterApp,
    picked: Option<usize>,
    window: &mut Window,
    cx: &mut Context<ProxyFilterApp>,
) {
    if let Some(dialog) = &mut app.notices {
        dialog.picked = picked;
        app.overlay_focus.focus(window, cx);
    }
    cx.notify();
}

fn row(index: usize, item: &'static Component, cx: &mut Context<ProxyFilterApp>) -> Stateful<Div> {
    let theme = cx.theme();
    let (hover, muted, ring) = (theme.secondary_hover, theme.muted_foreground, theme.primary);
    h_flex()
        .id(index)
        .tab_index(0)
        .role(Role::Button)
        .aria_label(format!("{} {} {}", item.name, item.version, item.license))
        .w_full()
        .min_w_0()
        .h(px(ROW_HEIGHT))
        .px_2()
        .gap_3()
        .items_center()
        .justify_between()
        .rounded(px(6.))
        .cursor_pointer()
        .hover(move |s| s.bg(hover))
        .focus_visible(move |s| s.border_1().border_color(ring))
        .on_click(cx.listener(move |this, _, window, cx| {
            show(this, Some(index), window, cx);
        }))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(BODY)
                .child(format!("{} {}", item.name, item.version)),
        )
        .child(
            div()
                .max_w(relative(0.5))
                .truncate()
                .text_size(CAPTION)
                .text_color(muted)
                .child(item.license),
        )
}

fn list(scroll: &UniformListScrollHandle, cx: &mut Context<ProxyFilterApp>) -> Div {
    let items = catalog();
    let rows = uniform_list(
        "third-party-list",
        items.len(),
        cx.processor(move |_, range: std::ops::Range<usize>, _, cx| {
            range
                .filter_map(|index| Some(row(index, items.get(index)?, cx)))
                .collect::<Vec<_>>()
        }),
    )
    .track_scroll(scroll)
    .size_full();
    v_flex()
        .flex_1()
        .min_h_0()
        .gap_2()
        .px_4()
        .py_3()
        .child(hint(tr::about_third_party_hint(items.len()), cx))
        .child(div().flex_1().min_h_0().child(rows))
}

fn detail(index: usize, item: &'static Component, cx: &mut Context<ProxyFilterApp>) -> Div {
    let theme = cx.theme();
    let (fg, muted, border) = (theme.foreground, theme.muted_foreground, theme.border);
    let header = h_flex()
        .w_full()
        .flex_shrink_0()
        .flex_wrap()
        .items_center()
        .gap_2()
        .child(
            Button::new("third-party-back")
                .icon(AssetIcon::ArrowLeft)
                .text_label(tr::about_third_party_back())
                .on_click(cx.listener(|this, _, window, cx| {
                    show(this, None, window, cx);
                })),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_size(BODY)
                .font_semibold()
                .text_color(fg)
                .child(format!("{} {} · {}", item.name, item.version, item.license)),
        )
        .child(
            Button::new("third-party-source")
                .icon(AssetIcon::Link)
                .text_label(tr::about_third_party_source())
                .on_click(cx.listener(move |this, _, _, cx| {
                    super::about::trigger_url(this, item.url, cx);
                })),
        );
    // One block per paragraph, so long lines wrap to the window.
    let paragraphs = item
        .texts
        .iter()
        .flat_map(|text| text.split("\n\n"))
        .map(|paragraph| div().w_full().child(paragraph));
    v_flex()
        .flex_1()
        .min_h_0()
        .gap_2()
        .px_4()
        .py_3()
        .child(header)
        .child(hint(item.url, cx))
        .children((!item.note.is_empty()).then(|| hint(item.note, cx)))
        .child(
            v_flex()
                // A new id for each component, so each opens at its top.
                .id(("third-party-text", index))
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .p_2()
                .gap_2()
                .rounded(px(6.))
                .border_1()
                .border_color(border)
                .text_size(CAPTION)
                .text_color(muted)
                .children(paragraphs),
        )
}

fn close(app: &mut ProxyFilterApp, cx: &mut Context<ProxyFilterApp>) {
    app.notices = None;
    cx.notify();
}

/// The dialog over the window: the list, or the license picked from it.
pub(in crate::ui) fn render_dialog(
    app: &ProxyFilterApp,
    cx: &mut Context<ProxyFilterApp>,
) -> Option<Stateful<Div>> {
    let dialog = app.notices.as_ref()?;
    let body = match dialog
        .picked
        .and_then(|index| Some((index, catalog().get(index)?)))
    {
        Some((index, item)) => detail(index, item, cx),
        None => list(&dialog.scroll, cx),
    };
    let theme = cx.theme();
    let (popover, border, dark) = (theme.popover, theme.border, theme.is_dark());
    let header = h_flex()
        .flex_shrink_0()
        .items_center()
        .justify_between()
        .px_4()
        .py_3()
        .border_b_1()
        .border_color(border)
        .child(
            div()
                .text_size(SECTION_TITLE)
                .font_semibold()
                .child(tr::about_third_party_title()),
        )
        .child(
            Button::new("third-party-close")
                .ghost()
                .icon(IconName::Close)
                .tooltip(common::close())
                .accessibility_label(common::close())
                .on_click(cx.listener(|this, _, _, cx| close(this, cx))),
        );
    let card = v_flex()
        .id("third-party-card")
        .rounded(CARD_RADIUS)
        .bg(popover)
        .border_1()
        .border_color(border)
        .shadow_lg()
        .overflow_hidden()
        .on_mouse_down(MouseButton::Left, overlay::keep_focus(cx))
        .child(header)
        .child(body);
    let card = resizable::dialog(app, SPEC, card, cx);
    Some(
        div()
            .id("third-party-backdrop")
            .occlude()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(hsla(0., 0., 0., if dark { 0.55 } else { 0.45 }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| close(this, cx)),
            )
            .child(card),
    )
}

#[cfg(test)]
mod tests {
    // Not `super::*`: gpui's glob brings its own `test` attribute.
    use super::{parse, NOTICES};

    #[test]
    fn every_shipped_component_has_its_license() {
        let items = parse(NOTICES, "");
        assert!(items.len() > 300, "only {} components", items.len());
        for name in [
            "Windows Packet Filter (WinpkFilter)",
            "Wintun",
            "WinDivert",
            "Lucide icons (some derived from Feather)",
            "tokio",
            "ring",
        ] {
            assert!(items.iter().any(|c| c.name == name), "missing {name}");
        }
        for item in &items {
            assert!(item.url.starts_with("https://") || item.url.starts_with("http://"));
            // Wintun's text comes from the driver archive at build time.
            assert!(
                !item.texts.is_empty() || item.name == "Wintun",
                "{} has no license text",
                item.name
            );
        }
    }

    #[test]
    fn a_build_that_carries_wintun_shows_its_license() {
        let items = parse(NOTICES, "terms\n");
        let wintun = items.iter().find(|c| c.name == "Wintun").unwrap();
        assert_eq!(wintun.texts, ["terms"]);
    }
}
