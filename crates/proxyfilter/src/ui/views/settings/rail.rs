//! Layout of the settings page: the rail with its search, and the column of
//! cards that scrolls on its own beside it.
use crate::i18n::{desk, settings as tr};
use crate::ui::fields::Field;
use crate::ui::search::Terms;
use crate::ui::tokens::{BODY, PAGE_TITLE, ROW_RADIUS};
use crate::ui::widgets::control::search_input;
use crate::ui::{components::card, widgets::dense_table, ProxyFilterApp, SettingsTab};
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::{
    h_flex, input::InputEvent, scroll::ScrollableElement, theme::ActiveTheme, v_flex, Icon,
    Sizable, StyledExt,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

const WIDTH: Pixels = px(208.);
const NARROW_WIDTH: Pixels = px(164.);
/// The cards widen with the window; past this a row's text and its control are
/// too far apart to read as one.
const COLUMN: Pixels = px(1440.);

/// One setting: its card and the words a search finds it by.
pub(super) struct Row {
    words: String,
    card: Div,
}

impl Row {
    pub(super) fn new(title: &str, hint: &str, card: Div) -> Self {
        Self {
            words: format!("{title} {hint}"),
            card,
        }
    }
}

pub(super) struct Section {
    icon: AssetIcon,
    title: &'static str,
    rows: Vec<Row>,
}

impl Section {
    pub(super) fn new(icon: AssetIcon, title: &'static str, rows: Vec<Row>) -> Self {
        Self { icon, title, rows }
    }
}

pub(in crate::ui) struct Screen {
    search: Field,
    scroll: ScrollHandle,
    _search_sub: Subscription,
}

impl Screen {
    pub(in crate::ui) fn new(window: &mut Window, cx: &mut Context<ProxyFilterApp>) -> Self {
        let search = Field::new("", desk::set_search, window, cx);
        let _search_sub = cx.subscribe(&search.entity(), |app, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                // What a search finds are settings, whichever entry was open.
                if !app.settings_page.search.text(cx).is_empty() {
                    app.settings_tab = SettingsTab::General;
                }
                app.settings_page.scroll.set_offset(Point::default());
                cx.notify();
            }
        });
        Self {
            search,
            scroll: ScrollHandle::new(),
            _search_sub,
        }
    }

    pub(in crate::ui) fn refresh(&self, window: &mut Window, cx: &mut App) {
        self.search.refresh(window, cx);
    }

    pub(in crate::ui) fn search(&self) -> &Field {
        &self.search
    }
}

/// Keep the rows a search finds; a hit in a section's own name keeps it whole.
fn found(sections: Vec<Section>, terms: &Terms) -> Vec<Section> {
    if terms.is_empty() {
        return sections;
    }
    sections
        .into_iter()
        .filter_map(|mut section| {
            if !terms.hit(&[section.title]) {
                section.rows.retain(|row| terms.hit(&[&row.words]));
            }
            (!section.rows.is_empty()).then_some(section)
        })
        .collect()
}

/// The section at the top of the column. Scrolled to the end, the last one
/// counts even though it can never reach the top.
fn current(scroll: &ScrollHandle, count: usize) -> usize {
    let (offset, furthest) = (scroll.offset().y, scroll.max_offset().y);
    if furthest > px(0.) && -offset >= furthest - px(2.) {
        return count.saturating_sub(1);
    }
    scroll.top_item().min(count.saturating_sub(1))
}

pub(super) fn sections(
    app: &ProxyFilterApp,
    all: Vec<Section>,
    cx: &mut Context<ProxyFilterApp>,
) -> Div {
    let titles: Vec<(AssetIcon, &'static str)> = all.iter().map(|s| (s.icon, s.title)).collect();
    let terms = Terms::new(&app.settings_page.search.text(cx));
    let shown = found(all, &terms);
    let at = shown
        .get(current(&app.settings_page.scroll, shown.len()))
        .map(|section| section.title);
    let listed: Vec<&'static str> = shown.iter().map(|section| section.title).collect();
    let theme = cx.theme();
    let column = if shown.is_empty() {
        v_flex()
            .size_full()
            .child(dense_table::empty(
                desk::set_none(),
                desk::set_none_hint(),
                None,
                cx,
            ))
            .into_any_element()
    } else {
        let blocks: Vec<Div> = shown
            .into_iter()
            .map(|section| {
                v_flex()
                    .flex_shrink_0()
                    .w_full()
                    .max_w(COLUMN)
                    .pb_4()
                    .gap_1()
                    .child(
                        div()
                            .pb_1()
                            .text_size(BODY)
                            .font_semibold()
                            .text_color(theme.foreground)
                            .child(section.title),
                    )
                    .children(
                        section
                            .rows
                            .into_iter()
                            .map(|row| card(cx).flex_shrink_0().py_2p5().child(row.card)),
                    )
            })
            .collect();
        scrolled(app, blocks)
    };
    frame(app, titles, &listed, at, column, cx)
}

/// A rail entry with a page of its own: the live log, or about.
pub(super) fn page(
    app: &ProxyFilterApp,
    body: AnyElement,
    cx: &mut Context<ProxyFilterApp>,
) -> Div {
    let titles = super::sections(app, cx)
        .iter()
        .map(|s| (s.icon, s.title))
        .collect();
    let column = scrolled(
        app,
        vec![div().flex_shrink_0().w_full().max_w(COLUMN).child(body)],
    );
    frame(app, titles, &[], None, column, cx)
}

fn scrolled(app: &ProxyFilterApp, blocks: Vec<Div>) -> AnyElement {
    let scroll = &app.settings_page.scroll;
    div()
        .relative()
        .size_full()
        .child(
            v_flex()
                .id("settings-column")
                .size_full()
                .track_scroll(scroll)
                .overflow_y_scroll()
                .pr_3()
                .children(blocks),
        )
        .vertical_scrollbar(scroll)
        .into_any_element()
}

fn frame(
    app: &ProxyFilterApp,
    titles: Vec<(AssetIcon, &'static str)>,
    listed: &[&'static str],
    at: Option<&'static str>,
    column: AnyElement,
    cx: &mut Context<ProxyFilterApp>,
) -> Div {
    let general = app.settings_tab == SettingsTab::General;
    let mut entries: Vec<AnyElement> = Vec::new();
    for (icon, title) in titles {
        let place = listed.iter().position(|t| *t == title);
        entries.push(
            entry(icon, title, general && at == Some(title), cx)
                // Nothing in this section matches the search.
                .when(general && place.is_none(), |e| e.opacity(0.45))
                .on_click(cx.listener(move |app, _, window, cx| {
                    go_to(app, title, window, cx);
                }))
                .into_any_element(),
        );
    }
    entries.push(
        div()
            .flex_shrink_0()
            .h(px(1.))
            .mx_2()
            .my_1()
            .bg(cx.theme().border)
            .into_any_element(),
    );
    for (icon, title, tab) in [
        (AssetIcon::FileText, tr::tab_live_logs(), SettingsTab::Logs),
        (AssetIcon::Info, tr::tab_about(), SettingsTab::About),
    ] {
        entries.push(
            entry(icon, title, app.settings_tab == tab, cx)
                .on_click(cx.listener(move |app, _, _, cx| {
                    app.settings_tab = tab;
                    app.settings_page.scroll.set_offset(Point::default());
                    cx.notify();
                }))
                .into_any_element(),
        );
    }
    let rail = v_flex()
        .flex_shrink_0()
        .w(if app.compact { NARROW_WIDTH } else { WIDTH })
        .h_full()
        .min_h_0()
        .gap_2()
        .child(
            div()
                .px_1()
                .text_size(PAGE_TITLE)
                .font_semibold()
                .child(crate::i18n::shell::settings()),
        )
        .child(search_input(
            &app.settings_page.search.entity(),
            desk::set_search(),
        ))
        .child(
            v_flex()
                .id("settings-rail")
                .role(Role::Navigation)
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .gap_0p5()
                .children(entries),
        );
    h_flex()
        .flex_1()
        .min_h_0()
        .w_full()
        .items_stretch()
        .gap_4()
        .child(rail)
        .child(div().flex_1().min_w_0().min_h_0().child(column))
}

fn entry(
    icon: AssetIcon,
    title: &'static str,
    active: bool,
    cx: &Context<ProxyFilterApp>,
) -> Stateful<Div> {
    let theme = cx.theme();
    let (hover, primary) = (theme.secondary_hover, theme.primary);
    h_flex()
        .id(SharedString::from(format!("settings-entry-{title}")))
        .role(Role::Link)
        .aria_label(title)
        .tab_index(0)
        .focus_visible(move |s| s.border_1().border_color(primary))
        .relative()
        .flex_shrink_0()
        // A long section name wraps rather than losing its end.
        .min_h(px(34.))
        .py_1()
        .px_3()
        .gap_2p5()
        .items_center()
        .rounded(ROW_RADIUS)
        .cursor_pointer()
        .text_size(BODY)
        .map(|e| {
            if active {
                e.bg(crate::ui::palette::nav_active_bg(cx))
                    .font_medium()
                    .child(
                        div()
                            .absolute()
                            .left_0()
                            .top(px(9.))
                            .w(px(3.))
                            .h(px(16.))
                            .rounded_full()
                            .bg(primary),
                    )
            } else {
                e.text_color(theme.muted_foreground)
                    .hover(move |s| s.bg(hover))
            }
        })
        .child(Icon::new(icon).with_size(px(15.)).text_color(if active {
            primary
        } else {
            theme.muted_foreground
        }))
        .child(div().min_w_0().child(title))
}

/// Scroll to a section. From the log or about page, open the settings first;
/// a search that hides the section is cleared.
fn go_to(
    app: &mut ProxyFilterApp,
    title: &'static str,
    window: &mut Window,
    cx: &mut Context<ProxyFilterApp>,
) {
    app.settings_tab = SettingsTab::General;
    let titles = |app: &ProxyFilterApp, cx: &mut Context<ProxyFilterApp>| -> Vec<&'static str> {
        let terms = Terms::new(&app.settings_page.search.text(cx));
        found(super::sections(app, cx), &terms)
            .iter()
            .map(|section| section.title)
            .collect()
    };
    let mut place = titles(app, cx).iter().position(|t| *t == title);
    if place.is_none() {
        app.settings_page.search.set_text("", window, cx);
        place = titles(app, cx).iter().position(|t| *t == title);
    }
    if let Some(place) = place {
        app.settings_page.scroll.scroll_to_top_of_item(place);
    }
    cx.notify();
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn a_search_keeps_matching_rows_and_whole_sections_by_name() {
        let all = || {
            vec![
                Section::new(
                    AssetIcon::Palette,
                    "Look",
                    vec![
                        Row::new("Theme", "dark", div()),
                        Row::new("Scale", "", div()),
                    ],
                ),
                Section::new(
                    AssetIcon::Power,
                    "Startup",
                    vec![Row::new("Tray", "", div())],
                ),
            ]
        };
        let brief = |text: &str| -> Vec<(&str, usize)> {
            found(all(), &Terms::new(text))
                .iter()
                .map(|s| (s.title, s.rows.len()))
                .collect()
        };
        assert_eq!(brief(""), [("Look", 2), ("Startup", 1)]);
        assert_eq!(brief("DARK"), [("Look", 1)]);
        assert_eq!(brief("look | tray"), [("Look", 2), ("Startup", 1)]);
        assert!(brief("nothing").is_empty());
    }
}
