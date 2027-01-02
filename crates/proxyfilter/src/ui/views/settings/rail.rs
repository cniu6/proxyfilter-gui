//! Layout of the settings page: the rail with its search, and the cards of the
//! chosen category, which scroll on their own beside it.
use super::Group;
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

const WIDTH: Pixels = px(208.);
const BAR_HEIGHT: Pixels = px(16.);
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
    group: Group,
    rows: Vec<Row>,
}

impl Section {
    pub(super) fn new(group: Group, rows: Vec<Row>) -> Self {
        Self { group, rows }
    }
}

/// An entry of the rail.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Entry {
    Group(Group),
    Logs,
    About,
}

pub(in crate::ui) struct Screen {
    search: Field,
    scroll: ScrollHandle,
    /// The category on screen.
    group: Group,
    /// Where the rail's entries were last drawn.
    marks: Rc<RefCell<Marks>>,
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
                app.settings_page.to_top();
                cx.notify();
            }
        });
        Self {
            search,
            scroll: ScrollHandle::new(),
            group: Group::default(),
            marks: Rc::default(),
            _search_sub,
        }
    }

    pub(in crate::ui) fn refresh(&self, window: &mut Window, cx: &mut App) {
        self.search.refresh(window, cx);
    }

    pub(in crate::ui) fn search(&self) -> &Field {
        &self.search
    }

    fn to_top(&self) {
        self.scroll.set_offset(Point::default());
    }
}

impl ProxyFilterApp {
    /// Bring one category of the settings to the front, ending any search.
    pub(in crate::ui) fn show_settings_group(
        &mut self,
        group: Group,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.settings_page.search.text(cx).is_empty() {
            self.settings_page.search.set_text("", window, cx);
        }
        self.settings_tab = SettingsTab::General;
        self.settings_page.group = group;
        self.settings_page.to_top();
        cx.notify();
    }
}

/// The rail entries' places, relative to the list that holds them.
#[derive(Default)]
struct Marks {
    origin: Pixels,
    rows: HashMap<Entry, Bounds<Pixels>>,
}

impl Marks {
    /// Where the accent bar sits beside `entry`, once it has been drawn.
    fn bar_top(&self, entry: Entry) -> Option<f32> {
        let row = self.rows.get(&entry)?;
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
    at: Entry,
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
            if !terms.hit(&[section.group.title()]) {
                section.rows.retain(|row| terms.hit(&[&row.words]));
            }
            (!section.rows.is_empty()).then_some(section)
        })
        .collect()
}

/// The chosen category, or what the search finds in all of them.
pub(super) fn general(app: &ProxyFilterApp, cx: &mut Context<ProxyFilterApp>) -> Div {
    let terms = Terms::new(&app.settings_page.search.text(cx));
    // Only what is on screen is built: every card costs layout on every frame.
    let (shown, matched, key) = if terms.is_empty() {
        let group = app.settings_page.group;
        (vec![group.section(app, cx)], None, group as u64)
    } else {
        let all = Group::ALL
            .iter()
            .map(|group| group.section(app, cx))
            .collect();
        let shown = found(all, &terms);
        let matched: Vec<Group> = shown.iter().map(|section| section.group).collect();
        // One key for the whole search, so that typing does not restart the fade.
        (shown, Some(matched), Group::ALL.len() as u64)
    };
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
                            .child(section.group.title()),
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
    frame(app, matched.as_deref(), key, column, cx)
}

/// A rail entry with a page of its own: the live log, or about.
pub(super) fn page(
    app: &ProxyFilterApp,
    body: AnyElement,
    cx: &mut Context<ProxyFilterApp>,
) -> Div {
    let column = scrolled(
        app,
        vec![div().flex_shrink_0().w_full().max_w(COLUMN).child(body)],
    );
    frame(app, None, 0, column, cx)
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

/// `matched` holds the categories a running search found something in.
fn frame(
    app: &ProxyFilterApp,
    matched: Option<&[Group]>,
    key: u64,
    column: AnyElement,
    cx: &mut Context<ProxyFilterApp>,
) -> Div {
    let marks = app.settings_page.marks.clone();
    let open = match app.settings_tab {
        SettingsTab::General => matched
            .is_none()
            .then_some(Entry::Group(app.settings_page.group)),
        SettingsTab::Logs => Some(Entry::Logs),
        SettingsTab::About => Some(Entry::About),
    };
    let measured = |at: Entry, row: Stateful<Div>| {
        let marks = marks.clone();
        div()
            .flex_shrink_0()
            .on_prepaint(move |bounds, window, _| {
                let moved = marks.borrow_mut().rows.insert(at, bounds) != Some(bounds);
                if moved && open == Some(at) {
                    window.on_next_frame(|window, _| window.refresh());
                }
            })
            .child(row)
            .into_any_element()
    };
    let mut entries: Vec<AnyElement> = Vec::new();
    for &group in Group::ALL {
        let at = Entry::Group(group);
        let row = entry(app, group.icon(), group.title(), open == Some(at), cx)
            // Nothing in this category matches the search.
            .when(matched.is_some_and(|m| !m.contains(&group)), |e| {
                e.opacity(0.45)
            })
            .on_click(cx.listener(move |app, _, window, cx| {
                app.show_settings_group(group, window, cx);
            }));
        entries.push(measured(at, row));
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
    for (icon, title, at, tab) in [
        (
            AssetIcon::FileText,
            tr::tab_live_logs(),
            Entry::Logs,
            SettingsTab::Logs,
        ),
        (
            AssetIcon::Info,
            tr::tab_about(),
            Entry::About,
            SettingsTab::About,
        ),
    ] {
        let row = entry(app, icon, title, open == Some(at), cx).on_click(cx.listener(
            move |app, _, _, cx| {
                app.settings_tab = tab;
                app.settings_page.to_top();
                cx.notify();
            },
        ));
        entries.push(measured(at, row));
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
            (app.settings_tab as u64) << 8 | key,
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

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn a_search_keeps_matching_rows_and_whole_sections_by_name() {
        let all = || {
            vec![
                Section::new(
                    Group::Look,
                    vec![
                        Row::new("Theme", "dark", div()),
                        Row::new("Scale", "", div()),
                    ],
                ),
                Section::new(Group::Start, vec![Row::new("Tray", "", div())]),
            ]
        };
        let brief = |text: &str| -> Vec<(Group, usize)> {
            found(all(), &Terms::new(text))
                .iter()
                .map(|s| (s.group, s.rows.len()))
                .collect()
        };
        assert_eq!(brief(""), [(Group::Look, 2), (Group::Start, 1)]);
        assert_eq!(brief("DARK"), [(Group::Look, 1)]);
        let by_name = format!("{} | tray", Group::Look.title());
        assert_eq!(brief(&by_name), [(Group::Look, 2), (Group::Start, 1)]);
        assert!(brief("nothing").is_empty());
    }

    #[test]
    fn search_keywords_match_boot_service_autostart_cli_and_agent() {
        let all = || {
            vec![
                Section::new(
                    Group::Start,
                    vec![Row::new("Pre-login daemon", "", div())
                        .with_keywords("boot service autostart systemd LaunchDaemon LocalSystem")],
                ),
                Section::new(
                    Group::Cli,
                    vec![Row::new("Local interface", "", div()).with_keywords("CLI Agent")],
                ),
            ]
        };
        let brief = |text: &str| -> Vec<Group> {
            found(all(), &Terms::new(text))
                .iter()
                .map(|s| s.group)
                .collect()
        };
        assert_eq!(brief("boot service"), [Group::Start]);
        assert_eq!(brief("autostart"), [Group::Start]);
        assert_eq!(brief("systemd"), [Group::Start]);
        assert_eq!(brief("CLI"), [Group::Cli]);
        assert_eq!(brief("Agent"), [Group::Cli]);
    }
}
