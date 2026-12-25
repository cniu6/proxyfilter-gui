//! Layout of the settings page: the rail with its search, and the column of
//! cards that scrolls on its own beside it.
use crate::i18n::{desk, settings as tr};
use crate::ui::fields::Field;
use crate::ui::search::Terms;
use crate::ui::tokens::{BODY, PAGE_TITLE, ROW_RADIUS};
use crate::ui::widgets::control::search_input;
use crate::ui::widgets::motion::{self, enter};
use crate::ui::{components::card, widgets::dense_table, ProxyFilterApp, SettingsTab};
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::base::motion::{transition_with_status, MotionStatus};
use gpui_kit::base::ElementExt;
use gpui_kit::component::{
    h_flex, input::InputEvent, scroll::ScrollableElement, theme::ActiveTheme, tooltip::Tooltip,
    v_flex, Icon, Sizable, StyledExt,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

const WIDTH: Pixels = px(208.);
const BAR_HEIGHT: Pixels = px(16.);
/// How long the scroll to a clicked section takes, and how often it moves.
const GLIDE: Duration = Duration::from_millis(280);
const GLIDE_STEP: Duration = Duration::from_millis(16);
const NARROW_WIDTH: Pixels = px(164.);
const ICON_WIDTH: Pixels = px(44.);
/// Below this content width the rail is icons only.
const ICONS_BELOW: Pixels = px(600.);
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

    pub(super) fn with_keywords(mut self, keywords: &str) -> Self {
        self.words.push(' ');
        self.words.push_str(keywords);
        self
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
    /// Where the rail's entries were last drawn.
    marks: Rc<RefCell<Marks>>,
    /// The section a click chose, and the scroll position that goes with it.
    held: Option<(&'static str, Pixels)>,
    /// The scroll on its way to a clicked section.
    glide: Option<Task<()>>,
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
                app.settings_page.stop();
                app.settings_page.scroll.set_offset(Point::default());
                cx.notify();
            }
        });
        Self {
            search,
            scroll: ScrollHandle::new(),
            marks: Rc::default(),
            held: None,
            glide: None,
            _search_sub,
        }
    }

    pub(in crate::ui) fn refresh(&self, window: &mut Window, cx: &mut App) {
        self.search.refresh(window, cx);
    }

    pub(in crate::ui) fn search(&self) -> &Field {
        &self.search
    }

    fn stop(&mut self) {
        self.held = None;
        self.glide = None;
    }

    /// The clicked section, for as long as the column stays where the click
    /// left it. Near the end it cannot reach the top, and the marker would
    /// otherwise move on to another entry.
    fn held_in(&self, listed: &[&'static str]) -> Option<&'static str> {
        self.held
            .filter(|(title, y)| listed.contains(title) && near(self.scroll.offset().y, *y))
            .map(|(title, _)| title)
    }
}

/// Scroll positions that are the same but for pixel rounding.
fn near(a: Pixels, b: Pixels) -> bool {
    (a - b).abs() <= px(1.)
}

/// The rail entries' places, relative to the list that holds them.
#[derive(Default)]
struct Marks {
    origin: Pixels,
    rows: HashMap<&'static str, Bounds<Pixels>>,
}

impl Marks {
    /// Where the accent bar sits beside `title`, once it has been drawn.
    fn bar_top(&self, title: &str) -> Option<f32> {
        let row = self.rows.get(title)?;
        Some(f32::from(
            row.origin.y - self.origin + (row.size.height - BAR_HEIGHT) / 2.,
        ))
    }
}

/// The accent bar of the rail. It slides to the entry that is open, like the
/// one of the main sidebar.
#[derive(IntoElement)]
struct Marker {
    marks: Rc<RefCell<Marks>>,
    at: &'static str,
}

impl RenderOnce for Marker {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Some(target) = self.marks.borrow().bar_top(self.at) else {
            window.request_animation_frame();
            return div().into_any_element();
        };
        let policy = motion::policy(cx);
        let motion = transition_with_status("settings-rail-marker", target, policy, window, cx);
        if matches!(motion.status, MotionStatus::Delayed | MotionStatus::Running) {
            window.request_animation_frame();
        }
        div()
            .absolute()
            .left_0()
            .top(px(motion.value))
            .w(px(3.))
            .h(BAR_HEIGHT)
            .rounded_full()
            .bg(cx.theme().primary)
            .into_any_element()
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
    let listed: Vec<&'static str> = shown.iter().map(|section| section.title).collect();
    let at = app.settings_page.held_in(&listed).or_else(|| {
        listed
            .get(current(&app.settings_page.scroll, listed.len()))
            .copied()
    });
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
    let marks = app.settings_page.marks.clone();
    let open = match app.settings_tab {
        SettingsTab::General => at,
        SettingsTab::Logs => Some(tr::tab_live_logs()),
        SettingsTab::About => Some(tr::tab_about()),
    };
    let measured = |title: &'static str, entry: Stateful<Div>| {
        let marks = marks.clone();
        div()
            .flex_shrink_0()
            .on_prepaint(move |bounds, window, _| {
                let moved = marks.borrow_mut().rows.insert(title, bounds) != Some(bounds);
                if moved && open == Some(title) {
                    window.on_next_frame(|window, _| window.refresh());
                }
            })
            .child(entry)
            .into_any_element()
    };
    let mut entries: Vec<AnyElement> = Vec::new();
    for (icon, title) in titles {
        let place = listed.iter().position(|t| *t == title);
        let row = entry(app, icon, title, general && at == Some(title), cx)
            // Nothing in this section matches the search.
            .when(general && place.is_none(), |e| e.opacity(0.45))
            .on_click(cx.listener(move |app, _, window, cx| {
                go_to(app, title, window, cx);
            }));
        entries.push(measured(title, row));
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
        let row = entry(app, icon, title, app.settings_tab == tab, cx).on_click(cx.listener(
            move |app, _, _, cx| {
                app.settings_tab = tab;
                app.settings_page.stop();
                app.settings_page.scroll.set_offset(Point::default());
                cx.notify();
            },
        ));
        entries.push(measured(title, row));
    }
    let small = icons_only(app, cx);
    let width = if small {
        ICON_WIDTH
    } else if app.compact {
        NARROW_WIDTH
    } else {
        WIDTH
    };
    let rail = v_flex()
        .flex_shrink_0()
        .w(width)
        .h_full()
        .min_h_0()
        .gap_2()
        .when(!small, |rail| {
            rail.child(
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
        })
        .child(
            v_flex()
                .id("settings-rail")
                .role(Role::Navigation)
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .child({
                    let marks = marks.clone();
                    v_flex()
                        .relative()
                        .flex_shrink_0()
                        .gap_0p5()
                        .on_prepaint(move |bounds, _, _| marks.borrow_mut().origin = bounds.top())
                        .children(entries)
                        .children(open.map(|at| Marker {
                            marks: app.settings_page.marks.clone(),
                            at,
                        }))
                }),
        );
    h_flex()
        .flex_1()
        .min_h_0()
        .w_full()
        .items_stretch()
        .gap_4()
        .child(rail)
        .child(enter(
            "settings-content",
            app.settings_tab as u64,
            div().flex_1().min_w_0().min_h_0().child(column),
        ))
}

/// A narrow page keeps only the section icons; the names move to tooltips.
/// A search in progress keeps the full list, so it can still be cleared.
fn icons_only(app: &ProxyFilterApp, cx: &App) -> bool {
    app.content_w < ICONS_BELOW && app.settings_page.search.text(cx).is_empty()
}

fn entry(
    app: &ProxyFilterApp,
    icon: AssetIcon,
    title: &'static str,
    active: bool,
    cx: &Context<ProxyFilterApp>,
) -> Stateful<Div> {
    let small = icons_only(app, cx);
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
        .when(small, |e| {
            e.tooltip(move |window, cx| Tooltip::new(title).build(window, cx))
        })
        .items_center()
        .rounded(ROW_RADIUS)
        .cursor_pointer()
        .text_size(BODY)
        .map(|e| {
            if active {
                e.bg(crate::ui::palette::nav_active_bg(cx)).font_medium()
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
        .when(!small, |e| {
            e.child(
                div()
                    .min_w_0()
                    .child(crate::ui::widgets::prose::prose(title)),
            )
        })
}

/// Scroll to a section. From the log or about page, open the settings first;
/// a search that hides the section is cleared.
fn go_to(
    app: &mut ProxyFilterApp,
    title: &'static str,
    window: &mut Window,
    cx: &mut Context<ProxyFilterApp>,
) {
    // The column on screen is the settings one only when it was open already;
    // otherwise there is nothing to scroll from.
    let shown = app.settings_tab == SettingsTab::General;
    app.settings_tab = SettingsTab::General;
    app.settings_page.stop();
    let titles = |app: &ProxyFilterApp, cx: &mut Context<ProxyFilterApp>| -> Vec<&'static str> {
        let terms = Terms::new(&app.settings_page.search.text(cx));
        found(super::sections(app, cx), &terms)
            .iter()
            .map(|section| section.title)
            .collect()
    };
    let mut place = titles(app, cx).iter().position(|t| *t == title);
    let listed = place.is_some();
    if place.is_none() {
        app.settings_page.search.set_text("", window, cx);
        place = titles(app, cx).iter().position(|t| *t == title);
    }
    if let Some(place) = place {
        if !(shown && listed && motion::switching(cx) && glide(app, title, place, cx)) {
            app.settings_page.scroll.scroll_to_top_of_item(place);
        }
    }
    cx.notify();
}

/// Scroll to the section at `place` over a short while. `false` when the
/// column has not been laid out, so the caller jumps instead.
fn glide(
    app: &mut ProxyFilterApp,
    title: &'static str,
    place: usize,
    cx: &mut Context<ProxyFilterApp>,
) -> bool {
    let scroll = app.settings_page.scroll.clone();
    let Some(item) = scroll.bounds_for_item(place) else {
        return false;
    };
    let from = scroll.offset().y;
    let furthest = scroll.max_offset().y;
    let to = (scroll.bounds().top() - item.top()).clamp(-furthest, px(0.));
    app.settings_page.held = Some((title, from));
    app.settings_page.glide = Some(cx.spawn(async move |weak, cx| {
        let started = Instant::now();
        let mut last = from;
        loop {
            cx.background_executor().timer(GLIDE_STEP).await;
            let done = started.elapsed().as_secs_f32() / GLIDE.as_secs_f32();
            let going = weak.update(cx, |app, cx| {
                // The wheel or the scrollbar has taken over.
                if !near(scroll.offset().y, last) {
                    app.settings_page.stop();
                    cx.notify();
                    return false;
                }
                last = glide_at(from, to, done);
                scroll.set_offset(point(scroll.offset().x, last));
                app.settings_page.held = Some((title, last));
                cx.notify();
                done < 1.
            });
            if !matches!(going, Ok(true)) {
                break;
            }
        }
    }));
    true
}

/// The position `done` (0 to 1) of the way, slowing into the target.
fn glide_at(from: Pixels, to: Pixels, done: f32) -> Pixels {
    let left = 1. - done.clamp(0., 1.);
    to + (from - to) * (left * left * left)
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn a_glide_starts_where_it_was_and_slows_into_the_section() {
        let (from, to) = (px(0.), px(-400.));
        assert_eq!(glide_at(from, to, 0.), from);
        assert_eq!(glide_at(from, to, 0.5), px(-350.));
        assert_eq!(glide_at(from, to, 1.), to);
        assert_eq!(glide_at(from, to, 3.), to);
    }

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

    #[test]
    fn search_keywords_match_boot_service_autostart_cli_and_agent() {
        let all = || {
            vec![
                Section::new(
                    AssetIcon::Server,
                    "System boot service",
                    vec![Row::new("Pre-login daemon", "", div())
                        .with_keywords("boot service autostart systemd LaunchDaemon LocalSystem")],
                ),
                Section::new(
                    AssetIcon::SquareTerminal,
                    "Command line",
                    vec![Row::new("Local interface", "", div()).with_keywords("CLI Agent")],
                ),
            ]
        };
        let brief = |text: &str| -> Vec<&str> {
            found(all(), &Terms::new(text))
                .iter()
                .map(|s| s.title)
                .collect()
        };
        assert_eq!(brief("boot service"), ["System boot service"]);
        assert_eq!(brief("autostart"), ["System boot service"]);
        assert_eq!(brief("systemd"), ["System boot service"]);
        assert_eq!(brief("CLI"), ["Command line"]);
        assert_eq!(brief("Agent"), ["Command line"]);
    }
}
