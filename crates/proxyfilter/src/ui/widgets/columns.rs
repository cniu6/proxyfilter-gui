//! Columns the user can size, hide, sort and filter from the table header.
//!
//! A table lists its columns once as [`Column`]s. [`fit`] turns that list, the
//! width of what the columns show and the saved changes into the columns shown
//! at the width at hand, and [`band`] draws the header with everything a cell
//! of it can do: a click sorts, the chevron at its end filters, a right click
//! opens the column menu, and the right edge drags. A double click on the edge
//! fits the column to its content. Columns that add up to more than the table
//! scroll sideways (`dense_table::sideways`).
use super::control::menu_item;
use super::dense_table::{self as dt, Col, Width};
use super::measure;
use crate::i18n::desk as tr;
use crate::ui::table_prefs::{TablePrefs, COLUMN_W};
use crate::ui::tokens::{CAPTION, TABLE_CELL_PAD, TABLE_HEADER_H, TABLE_TEXT};
use crate::ui::ProxyFilterApp;
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::base::ElementExt;
use gpui_kit::component::menu::{ContextMenuExt, DropdownMenu, PopupMenu, PopupMenuItem};
use gpui_kit::component::{button::Button, h_flex, theme::ActiveTheme, Icon, Sizable, StyledExt};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::borrow::Cow;
use std::collections::HashMap;

/// What each column needs to show its title and content whole.
pub(crate) type Natural = HashMap<&'static str, f32>;

/// A single very long value does not push every other column off the screen;
/// dragging or double-clicking the edge still shows all of it.
const CONTENT_MAX: f32 = 640.;
/// Room for the sort arrow beside a title.
const SORT_MARK: f32 = 18.;
const PADDING: f32 = 2. * 10.;

/// Widen `key` to fit every one of `texts`, plus `chrome` for what stands
/// beside the text in the cell (icons, badges, buttons).
pub(crate) fn content<'a>(
    natural: &mut Natural,
    cx: &App,
    key: &'static str,
    texts: impl IntoIterator<Item = Cow<'a, str>>,
    chrome: f32,
) {
    let width = measure::widest(cx, texts, TABLE_TEXT);
    if width > 0. {
        at_least(natural, key, width + chrome + PADDING + 2.);
    }
}

/// Widen `key` to at least `width`.
pub(crate) fn at_least(natural: &mut Natural, key: &'static str, width: f32) {
    if !width.is_finite() || width <= 0. {
        return;
    }
    let now = natural.entry(key).or_insert(0.);
    *now = now.max(width.ceil());
}

/// Widen each column to fit its title.
pub(crate) fn titles<'a>(
    natural: &mut Natural,
    cx: &App,
    titles: impl IntoIterator<Item = (&'static str, &'a str)>,
) {
    for (key, title) in titles {
        if !title.is_empty() {
            let width = measure::text(cx, title, CAPTION) + SORT_MARK;
            at_least(natural, key, width + f32::from(TABLE_CELL_PAD) * 2. + 2.);
        }
    }
}

/// One column of a table the user can change.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Column {
    /// Name in the preferences file.
    pub key: &'static str,
    pub col: Col,
    /// When room runs out, the highest value leaves first; 0 always stays
    /// and cannot be hidden.
    pub drop: u8,
}

/// A column with its final geometry.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Shown {
    pub key: &'static str,
    pub col: Col,
}

fn least(col: Col) -> f32 {
    match col.width {
        Width::Fixed(width) => width,
        Width::Grow { min, .. } => min,
    }
}

/// Set once per table: every page inset, border and rail around its columns.
pub(crate) const FRAME: f32 = 4.;

/// The width the drawn columns need side by side.
pub(crate) fn span(shown: &[Shown]) -> f32 {
    shown.iter().map(|s| least(s.col)).sum()
}

/// The columns to draw in `room` logical pixels.
///
/// Hidden ones are left out and the least important ones step aside until the
/// rest fit at their smallest. Spare room then goes to the columns whose
/// content is cut off, the smallest shortfall first, so the table follows both
/// the window and what it shows. A dragged column keeps exactly its width, and
/// if that adds up to more than `room` the table scrolls sideways.
pub(crate) fn fit(
    table: &str,
    columns: &[Column],
    prefs: &TablePrefs,
    room: f32,
    natural: &Natural,
) -> Vec<Shown> {
    let room = if room.is_finite() { room.max(0.) } else { 0. };
    let dragged = |key: &str| prefs.width(table, key).map(f32::from);
    let mut shown: Vec<&Column> = columns
        .iter()
        .filter(|c| c.drop == 0 || !prefs.is_hidden(table, c.key))
        .collect();
    // Widening one column scrolls the table; it must not make others leave.
    let needed = |c: &Column| dragged(c.key).map_or(least(c.col), |w| w.min(least(c.col)));
    while shown.iter().map(|c| needed(c)).sum::<f32>() > room {
        let Some(ix) = (0..shown.len())
            .filter(|&ix| shown[ix].drop > 0)
            .max_by_key(|&ix| shown[ix].drop)
        else {
            break;
        };
        shown.remove(ix);
    }

    // Hands the room still free to the `open` columns whose content is cut off.
    let share = |widths: &mut [f32], open: &dyn Fn(&Column) -> bool| {
        let mut short: Vec<(usize, f32)> = shown
            .iter()
            .enumerate()
            .filter(|(_, c)| open(c))
            .filter_map(|(ix, c)| {
                let raw = *natural.get(c.key)?;
                if !raw.is_finite() || raw <= 0. {
                    return None;
                }
                let want = raw.min(CONTENT_MAX) - widths[ix];
                (want > 0.).then_some((ix, want))
            })
            .collect();
        short.sort_by(|a, b| a.1.total_cmp(&b.1));
        let mut spare = (room - widths.iter().sum::<f32>()).max(0.);
        let mut left = short.len();
        for (ix, want) in short {
            let grant = want.min((spare / left as f32).floor());
            widths[ix] += grant;
            spare -= grant;
            left -= 1;
        }
    };
    // What each column would get untouched. A widened column is only charged
    // that much, so the others stay as they were and the table scrolls; a
    // narrowed one hands the difference on.
    let mut auto: Vec<f32> = shown.iter().map(|c| least(c.col)).collect();
    share(&mut auto, &|_| true);
    let mut widths: Vec<f32> = shown
        .iter()
        .zip(&auto)
        .map(|(c, auto)| dragged(c.key).map_or(least(c.col), |w| w.min(*auto)))
        .collect();
    share(&mut widths, &|c| dragged(c.key).is_none());

    shown
        .into_iter()
        .zip(widths)
        .map(|(c, width)| {
            let mut col = c.col;
            col.width = match (dragged(c.key), col.width) {
                (Some(width), _) => Width::Fixed(width),
                (None, Width::Fixed(_)) => Width::Fixed(width),
                (None, Width::Grow { weight, .. }) => Width::Grow { min: width, weight },
            };
            Shown { key: c.key, col }
        })
        .collect()
}

/// A column's right edge under the pointer.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ColumnDrag {
    pub table: &'static str,
    pub column: &'static str,
    grab: Pixels,
    width: Pixels,
}

impl ColumnDrag {
    pub(crate) fn width_at(&self, x: Pixels) -> u16 {
        let (low, high) = (*COLUMN_W.start(), *COLUMN_W.end());
        let base = f32::from(self.width);
        let fallback = if base.is_finite() {
            base
        } else {
            f32::from(low)
        };
        let raw = f32::from(self.width + x - self.grab);
        let target = if raw.is_finite() { raw } else { fallback };
        target.clamp(f32::from(low), f32::from(high)).round() as u16
    }
}

type Pick = std::rc::Rc<dyn Fn(&mut ProxyFilterApp, &mut Context<ProxyFilterApp>)>;
type SortBy = std::rc::Rc<dyn Fn(&mut ProxyFilterApp, Option<bool>)>;
type Click = std::rc::Rc<dyn Fn(&mut ProxyFilterApp)>;

/// One entry of a header filter.
pub(crate) struct Choice {
    pub label: SharedString,
    pub on: bool,
    pub pick: Pick,
}

/// What a header cell shows and does.
pub(crate) struct Head {
    pub title: SharedString,
    /// Figure above the title, such as a total.
    pub figure: Option<SharedString>,
    /// `Some(descending)` while the table is sorted by this column.
    pub sorted: Option<bool>,
    /// Sort by this column: descending, ascending, or `None` for the default.
    pub sort: Option<SortBy>,
    /// A header click, which may cycle through the orders.
    pub click: Option<Click>,
    /// Rows keep their places while the pointer rests on them.
    pub held: bool,
    pub filter: Vec<Choice>,
    pub filtered: bool,
    /// A control right after the title, such as a refresh button.
    pub tool: Option<AnyElement>,
    /// Centre the title over a mark in the cells: how far in it starts, and
    /// how wide it is.
    pub over: Option<(Pixels, Pixels)>,
}

impl Head {
    pub(crate) fn new(title: impl Into<SharedString>) -> Self {
        Self {
            title: title.into(),
            figure: None,
            sorted: None,
            sort: None,
            click: None,
            held: false,
            filter: Vec::new(),
            filtered: false,
            tool: None,
            over: None,
        }
    }
}

/// Every column the table has, for its "columns" menu.
#[derive(Clone)]
pub(crate) struct Table {
    pub key: &'static str,
    pub all: Vec<(Column, SharedString)>,
    /// Keys the user hid.
    pub hidden: Vec<&'static str>,
}

impl Table {
    pub(crate) fn new(
        key: &'static str,
        all: Vec<(Column, SharedString)>,
        prefs: &TablePrefs,
    ) -> Self {
        let hidden = all
            .iter()
            .map(|(column, _)| column.key)
            .filter(|column| prefs.is_hidden(key, column))
            .collect();
        Self { key, all, hidden }
    }
}

/// The header band for `shown`, one [`Head`] per column in the same order.
pub(crate) fn band(
    table: &Table,
    shown: &[Shown],
    heads: Vec<Head>,
    height: Pixels,
    natural: &Natural,
    app: &ProxyFilterApp,
    cx: &Context<ProxyFilterApp>,
) -> Div {
    let theme = cx.theme();
    let mut band = h_flex()
        .flex_shrink_0()
        .w_full()
        .min_w_0()
        .h(height.max(TABLE_HEADER_H))
        .border_b_1()
        .border_color(theme.border)
        .text_size(crate::ui::tokens::CAPTION)
        .text_color(theme.muted_foreground)
        .child(dt::rail(false, theme.primary));
    // Columns that stretch, left of the one at hand: a drag pins them so the
    // edge stays under the pointer.
    let mut stretching = Vec::new();
    for (column, head) in shown.iter().zip(heads) {
        let edge = Edge {
            fit: natural
                .get(column.key)
                .copied()
                .filter(|w| w.is_finite() && *w > 0.)
                .map(|w| {
                    w.ceil()
                        .clamp(f32::from(*COLUMN_W.start()), f32::from(*COLUMN_W.end()))
                        as u16
                }),
            pin: stretching.clone(),
        };
        band = band.child(cell(table, *column, head, edge, app, cx));
        if matches!(column.col.width, Width::Grow { .. }) {
            stretching.push(column.key);
        }
    }
    band
}

/// What a column's right edge needs to know.
struct Edge {
    /// The width that shows the column's content whole.
    fit: Option<u16>,
    pin: Vec<&'static str>,
}

fn cell(
    table: &Table,
    shown: Shown,
    head: Head,
    grip: Edge,
    app: &ProxyFilterApp,
    cx: &Context<ProxyFilterApp>,
) -> AnyElement {
    let theme = cx.theme();
    let (table_key, key) = (table.key, shown.key);
    let id = SharedString::from(format!("{table_key}-head-{key}"));
    let active = head.sorted.is_some();
    let end = shown.col.align == dt::Align::End;
    let hover = theme.foreground;
    let click = head.click.clone();
    let label = h_flex()
        .min_w_0()
        .items_center()
        .gap_1()
        .when(active, |d| d.text_color(theme.foreground).font_medium())
        .child(
            div()
                .min_w_0()
                .truncate()
                .when_some(head.over, |d, (lead, width)| {
                    d.ml(lead).w(width).text_center()
                })
                .child(head.title.clone()),
        )
        .when_some(head.sorted, |d, desc| {
            let icon = if head.held {
                AssetIcon::Pause
            } else if desc {
                AssetIcon::ChevronDown
            } else {
                AssetIcon::ChevronUp
            };
            d.child(
                Icon::new(icon)
                    .with_size(px(if head.held { 10. } else { 12. }))
                    .text_color(theme.foreground),
            )
        });
    let filter = (!head.filter.is_empty()).then(|| {
        filter_button(&id, &head.title, head.filter, head.filtered, cx).into_any_element()
    });
    // The whole head sorts, not only its words.
    let text = div()
        .id(SharedString::from(format!("{id}-label")))
        .flex()
        .flex_col()
        .justify_center()
        .flex_1()
        .h_full()
        .min_w_0()
        .when_some(click, |d, click| {
            d.cursor_pointer()
                .tab_index(0)
                .role(Role::Button)
                .aria_label(head.title.clone())
                .focus_visible(|s| s.border_1().border_color(theme.ring))
                .hover(move |s| s.text_color(hover))
                .on_click(cx.listener(move |app, _, _, cx| {
                    click(app);
                    cx.notify();
                }))
        })
        .when(end, |d| d.items_end())
        .when_some(head.figure, |d, figure| {
            d.child(
                div()
                    .max_w_full()
                    .truncate()
                    .text_size(crate::ui::tokens::NAV_TEXT)
                    .text_color(theme.foreground)
                    .child(figure),
            )
        })
        .child(
            h_flex()
                .max_w_full()
                .gap_1()
                .child(label)
                .children(head.tool.map(|tool| {
                    div()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(tool)
                })),
        );

    let cells = app.desk.header_cells.clone();
    let weak = cx.weak_entity();
    let menu_table = table.clone();
    let sort = head.sort.clone();
    let sorted = head.sorted;
    dt::cell(shown.col)
        .id(id)
        .relative()
        .on_prepaint(move |bounds, _, _| {
            cells.borrow_mut().insert((table_key, key), bounds);
        })
        .child(text)
        .children(filter)
        .child(edge(table, key, grip, app.desk.column_drag.is_some(), cx))
        .context_menu(move |menu, _, _| {
            column_menu(menu, &weak, &menu_table, key, sort.clone(), sorted)
        })
        .into_any_element()
}

/// The strip over a column's right edge that sizes it.
fn edge(
    table: &Table,
    key: &'static str,
    grip: Edge,
    dragging: bool,
    cx: &Context<ProxyFilterApp>,
) -> Stateful<Div> {
    let table_key = table.key;
    let line = cx.theme().primary;
    let group = SharedString::from(format!("{table_key}-edge-{key}"));
    div()
        .id(group.clone())
        .group(group.clone())
        .absolute()
        .top_0()
        .bottom_0()
        .right_0()
        .w(px(8.))
        .flex()
        .justify_end()
        .items_center()
        .cursor_col_resize()
        // While an edge moves, the window must see the pointer over it too.
        .when(!dragging, |edge| edge.occlude())
        .tooltip(|window, cx| {
            gpui_kit::component::tooltip::Tooltip::new(tr::fit_tip()).build(window, cx)
        })
        .child(
            div()
                .w(px(2.))
                .h(relative(0.6))
                .rounded_full()
                .group_hover(group, move |s| s.bg(line)),
        )
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |app, event: &MouseDownEvent, _, cx| {
                cx.stop_propagation();
                if event.click_count >= 2 {
                    app.desk.column_drag = None;
                    app.desk.tables.set_width(table_key, key, grip.fit);
                    app.save_ui_prefs();
                } else {
                    app.desk.column_drag = grab(app, table_key, key, &grip.pin, event.position.x);
                }
                cx.notify();
            }),
        )
}

/// Start sizing `key` at pointer `x`, holding the stretching columns before it
/// at the widths they have now.
fn grab(
    app: &mut ProxyFilterApp,
    table: &'static str,
    column: &'static str,
    pin: &[&'static str],
    x: Pixels,
) -> Option<ColumnDrag> {
    let cells = app.desk.header_cells.clone();
    let cells = cells.borrow();
    let width_of = |key| cells.get(&(table, key)).map(|bounds| bounds.size.width);
    let width = width_of(column)?;
    for &key in pin {
        if app.desk.tables.width(table, key).is_none() {
            if let Some(width) = width_of(key) {
                let width = f32::from(width).round() as u16;
                app.desk.tables.set_width(table, key, Some(width));
            }
        }
    }
    Some(ColumnDrag {
        table,
        column,
        grab: x,
        width,
    })
}

fn filter_button(
    id: &SharedString,
    title: &SharedString,
    choices: Vec<Choice>,
    filtered: bool,
    cx: &Context<ProxyFilterApp>,
) -> impl IntoElement {
    use super::control::ControlExt;
    use gpui_kit::component::button::ButtonVariants;
    let weak = cx.weak_entity();
    let accent = cx.theme().primary;
    let tip = tr::filter_by(title);
    let choices = std::rc::Rc::new(choices);
    Button::new(SharedString::from(format!("{id}-filter")))
        .ghost()
        .dense()
        .w(px(20.))
        .px_0()
        .child(
            Icon::new(if filtered {
                AssetIcon::Funnel
            } else {
                AssetIcon::ChevronDown
            })
            .with_size(px(12.))
            .when(filtered, |icon| icon.text_color(accent)),
        )
        .tooltip(tip.clone())
        .accessibility_label(tip)
        .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
            choices.iter().fold(menu, |menu, choice| {
                let (weak, pick) = (weak.clone(), choice.pick.clone());
                menu.item(menu_item(choice.label.clone()).checked(choice.on).on_click(
                    move |_, _, cx| {
                        let _ = weak.update(cx, |app, cx| {
                            pick(app, cx);
                            cx.notify();
                        });
                    },
                ))
            })
        })
}

/// The right-click menu of one header cell.
fn column_menu(
    menu: PopupMenu,
    weak: &WeakEntity<ProxyFilterApp>,
    table: &Table,
    key: &'static str,
    sort: Option<SortBy>,
    sorted: Option<bool>,
) -> PopupMenu {
    let run = |act: Box<dyn Fn(&mut ProxyFilterApp)>| {
        let weak = weak.clone();
        move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
            let _ = weak.update(cx, |app, cx| {
                act(app);
                app.save_ui_prefs();
                cx.notify();
            });
        }
    };
    let table_key = table.key;
    use crate::ui::widgets::control::menu_item_icon;
    use gpui_kit::assets::IconName as AssetIcon;
    let mut menu = menu;
    if let Some(sort) = sort {
        for (label, way, icon) in [
            (tr::sort_asc(), Some(false), AssetIcon::ArrowUp),
            (tr::sort_desc(), Some(true), AssetIcon::ArrowDown),
            (tr::sort_none(), None, AssetIcon::ArrowLeftRight),
        ] {
            let sort = sort.clone();
            menu = menu.item(
                menu_item_icon(icon, label)
                    .checked(way.is_some() && sorted == way)
                    .on_click(run(Box::new(move |app| sort(app, way)))),
            );
        }
        menu = menu.item(PopupMenuItem::separator());
    }
    let hideable = table
        .all
        .iter()
        .any(|(column, _)| column.key == key && column.drop > 0);
    menu = menu
        .item(
            menu_item_icon(AssetIcon::Ban, tr::hide_col())
                .disabled(!hideable)
                .on_click(run(Box::new(move |app| {
                    app.desk.tables.set_hidden(table_key, key, true)
                }))),
        )
        .item(
            menu_item_icon(AssetIcon::SlidersHorizontal, tr::reset_width()).on_click(run(
                Box::new(move |app| app.desk.tables.set_width(table_key, key, None)),
            )),
        )
        .item(PopupMenuItem::separator())
        .item(PopupMenuItem::label(tr::show_cols()));
    for (column, title) in table.all.iter().filter(|(column, _)| column.drop > 0) {
        let name = column.key;
        let shown = !table.hidden.contains(&name);
        menu = menu.item(
            menu_item(title.clone())
                .checked(shown)
                .on_click(run(Box::new(move |app| {
                    let hidden = app.desk.tables.is_hidden(table_key, name);
                    app.desk.tables.set_hidden(table_key, name, !hidden);
                }))),
        );
    }
    menu.item(PopupMenuItem::separator()).item(
        menu_item_icon(AssetIcon::RefreshCcw, tr::reset_cols())
            .on_click(run(Box::new(move |app| app.desk.tables.reset(table_key)))),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    const COLUMNS: [Column; 4] = [
        Column {
            key: "name",
            col: Col::grow_by(120., 1.),
            drop: 0,
        },
        Column {
            key: "pid",
            col: Col::fixed(60.),
            drop: 3,
        },
        Column {
            key: "rule",
            col: Col::grow_by(100., 1.),
            drop: 1,
        },
        Column {
            key: "size",
            col: Col::fixed(80.),
            drop: 2,
        },
    ];

    fn keys(shown: &[Shown]) -> Vec<&'static str> {
        shown.iter().map(|s| s.key).collect()
    }

    fn plain(prefs: &TablePrefs, room: f32) -> Vec<Shown> {
        fit("t", &COLUMNS, prefs, room, &Natural::new())
    }

    fn widths(shown: &[Shown]) -> Vec<f32> {
        shown.iter().map(|s| least(s.col)).collect()
    }

    #[test]
    fn the_least_important_columns_leave_first() {
        let prefs = TablePrefs::default();
        let at = |room| keys(&plain(&prefs, room));
        assert_eq!(at(400.), ["name", "pid", "rule", "size"]);
        assert_eq!(at(320.), ["name", "rule", "size"]);
        assert_eq!(at(250.), ["name", "rule"]);
        assert_eq!(at(130.), ["name"]);
    }

    #[test]
    fn hidden_and_dragged_columns_follow_the_saved_choice() {
        let mut prefs = TablePrefs::default();
        prefs.set_hidden("t", "size", true);
        prefs.set_hidden("t", "name", true);
        prefs.set_width("t", "pid", Some(90));
        let shown = plain(&prefs, 600.);
        assert_eq!(keys(&shown), ["name", "pid", "rule"], "name always stays");
        assert_eq!(shown[1].col.width, Width::Fixed(90.));
    }

    #[test]
    fn spare_room_goes_to_the_content_that_is_cut_off() {
        let prefs = TablePrefs::default();
        let natural = Natural::from([("name", 150.), ("rule", 400.), ("pid", 70.)]);
        let at = |room| widths(&fit("t", &COLUMNS, &prefs, room, &natural));
        // 360 is taken by the smallest widths; 40 more: pid and name first.
        assert_eq!(at(400.), [135., 70., 115., 80.]);
        // Room for everything: each column gets what its content needs.
        assert_eq!(at(800.), [150., 70., 400., 80.]);
    }

    #[test]
    fn a_dragged_column_keeps_its_width_and_the_table_scrolls() {
        let mut prefs = TablePrefs::default();
        prefs.set_width("t", "name", Some(900));
        let shown = plain(&prefs, 500.);
        assert_eq!(keys(&shown), ["name", "pid", "rule", "size"]);
        assert_eq!(shown[0].col.width, Width::Fixed(900.));
        assert!(span(&shown) > 500.);
    }

    #[test]
    fn widening_leaves_the_others_and_narrowing_frees_room() {
        let natural = Natural::from([("name", 150.), ("rule", 400.), ("pid", 70.)]);
        let at = |name| {
            let mut prefs = TablePrefs::default();
            prefs.set_width("t", "name", Some(name));
            widths(&fit("t", &COLUMNS, &prefs, 400., &natural))
        };
        assert_eq!(at(300), [300., 70., 115., 80.]);
        assert_eq!(at(120), [120., 70., 130., 80.]);
    }

    #[test]
    fn an_edge_follows_the_pointer_between_the_limits() {
        let drag = ColumnDrag {
            table: "t",
            column: "name",
            grab: px(100.),
            width: px(200.),
        };
        assert_eq!(drag.width_at(px(130.)), 230);
        assert_eq!(drag.width_at(px(5000.)), 900);
        assert_eq!(drag.width_at(px(-900.)), 44);
    }

    #[test]
    fn non_finite_inputs_keep_columns_within_bounds_and_drop_optional_columns() {
        let drag = ColumnDrag {
            table: "t",
            column: "name",
            grab: px(100.),
            width: px(200.),
        };
        assert_eq!(drag.width_at(px(f32::NAN)), 200);
        assert_eq!(drag.width_at(px(f32::INFINITY)), 200);
        assert_eq!(drag.width_at(px(f32::NEG_INFINITY)), 200);

        let mut natural = Natural::new();
        at_least(&mut natural, "name", 180.);
        at_least(&mut natural, "name", f32::NAN);
        at_least(&mut natural, "name", f32::INFINITY);
        at_least(&mut natural, "name", -50.);
        assert_eq!(natural.get("name").copied(), Some(180.));

        let prefs = TablePrefs::default();
        let shown = fit("t", &COLUMNS, &prefs, f32::NAN, &natural);
        assert_eq!(keys(&shown), ["name"]);
        assert!(widths(&shown).into_iter().all(f32::is_finite));
    }
}
