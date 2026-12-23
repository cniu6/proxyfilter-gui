//! Columns the user can size, hide, sort and filter from the table header.
//!
//! A table lists its columns once as [`Column`]s. [`fit`] turns that list and
//! the saved changes into the columns shown at the width at hand, and
//! [`head`] draws one header cell with everything it can do: a click sorts, the
//! chevron at its end filters, a right click opens the column menu, and the
//! right edge drags (a double click gives the column its own width back).
use super::control::menu_item;
use super::dense_table::{self as dt, Col, Width};
use crate::i18n::desk as tr;
use crate::ui::table_prefs::{TablePrefs, COLUMN_W};
use crate::ui::tokens::TABLE_HEADER_H;
use crate::ui::ProxyFilterApp;
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::base::ElementExt;
use gpui_kit::component::menu::{ContextMenuExt, DropdownMenu, PopupMenu, PopupMenuItem};
use gpui_kit::component::{button::Button, h_flex, theme::ActiveTheme, Icon, Sizable, StyledExt};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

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

/// The columns to draw in `room` logical pixels: hidden ones are left out,
/// dragged ones keep their width, and the least important ones step aside
/// until the rest fit.
pub(crate) fn fit(table: &str, columns: &[Column], prefs: &TablePrefs, room: f32) -> Vec<Shown> {
    let mut shown: Vec<(u8, Shown)> = columns
        .iter()
        .filter(|c| c.drop == 0 || !prefs.is_hidden(table, c.key))
        .map(|c| {
            let mut col = c.col;
            if let Some(width) = prefs.width(table, c.key) {
                col.width = Width::Fixed(f32::from(width));
            }
            (c.drop, Shown { key: c.key, col })
        })
        .collect();
    while shown.iter().map(|(_, s)| least(s.col)).sum::<f32>() > room {
        let Some(ix) = (0..shown.len())
            .filter(|&ix| shown[ix].0 > 0)
            .max_by_key(|&ix| shown[ix].0)
        else {
            break;
        };
        shown.remove(ix);
    }
    // Columns that always stay may still be too wide together after a drag or
    // a window resize: let the dragged ones give way evenly.
    let total: f32 = shown.iter().map(|(_, s)| least(s.col)).sum();
    if total > room && room > 0. {
        let scale = room / total;
        for (_, s) in &mut shown {
            s.col.width = match s.col.width {
                Width::Fixed(width) => Width::Fixed((width * scale).floor()),
                Width::Grow { min, weight } => Width::Grow {
                    min: (min * scale).floor(),
                    weight,
                },
            };
        }
    }
    // With every column dragged, the last text column takes what is left.
    if !shown
        .iter()
        .any(|(_, s)| matches!(s.col.width, Width::Grow { .. }))
    {
        let growing = columns
            .iter()
            .rfind(|c| {
                matches!(c.col.width, Width::Grow { .. })
                    && shown.iter().any(|(_, s)| s.key == c.key)
            })
            .map(|c| c.key);
        if let Some((_, s)) = shown.iter_mut().find(|(_, s)| Some(s.key) == growing) {
            s.col.width = Width::Grow {
                min: least(s.col),
                weight: 1.,
            };
        }
    }
    shown.into_iter().map(|(_, s)| s).collect()
}

/// A column's right edge under the pointer.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ColumnDrag {
    pub table: &'static str,
    pub column: &'static str,
    grab: Pixels,
    width: Pixels,
    /// How much wider the column may get before others lose their minimum.
    slack: Pixels,
}

impl ColumnDrag {
    pub(crate) fn width_at(&self, x: Pixels) -> u16 {
        let widest = f32::from(self.width + self.slack).max(f32::from(self.width));
        let low = f32::from(*COLUMN_W.start());
        f32::from(self.width + x - self.grab)
            .clamp(low, widest.max(low))
            .round() as u16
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
    for (column, head) in shown.iter().zip(heads) {
        band = band.child(cell(table, *column, head, app, cx));
    }
    band
}

fn cell(
    table: &Table,
    shown: Shown,
    head: Head,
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
        .child(div().min_w_0().truncate().child(head.title.clone()))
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
                .focus_visible(|s| s.border_1().border_color(theme.primary))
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
    // A narrow column that always shows holds controls, not text to widen.
    let sizable = !table
        .all
        .iter()
        .any(|(c, _)| c.key == key && c.drop == 0 && matches!(c.col.width, Width::Fixed(_)));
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
        .when(sizable, |cell| {
            cell.child(edge(table, key, app.desk.column_drag.is_some(), cx))
        })
        .context_menu(move |menu, _, _| {
            column_menu(menu, &weak, &menu_table, key, sort.clone(), sorted)
        })
        .into_any_element()
}

/// The strip over a column's right edge that sizes it.
fn edge(
    table: &Table,
    key: &'static str,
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
            gpui_kit::component::tooltip::Tooltip::new(tr::resize_tip()).build(window, cx)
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
                    app.desk.tables.set_width(table_key, key, None);
                    app.save_ui_prefs();
                } else {
                    app.desk.column_drag = grab(app, table_key, key, event.position.x);
                }
                cx.notify();
            }),
        )
}

/// Start sizing `key` at pointer `x`. The other columns can shrink to a third
/// of what they show now, never less than the narrowest column.
fn grab(
    app: &ProxyFilterApp,
    table: &'static str,
    column: &'static str,
    x: Pixels,
) -> Option<ColumnDrag> {
    let cells = app.desk.header_cells.borrow();
    let own = cells.get(&(table, column))?.size.width;
    let slack = cells
        .iter()
        .filter(|((t, c), _)| *t == table && *c != column)
        .filter(|((t, c), _)| app.desk.tables.width(t, c).is_none())
        .map(|(_, bounds)| (f32::from(bounds.size.width) * 0.4).max(0.))
        .sum::<f32>();
    Some(ColumnDrag {
        table,
        column,
        grab: x,
        width: own,
        slack: px(slack),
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
    let mut menu = menu;
    if let Some(sort) = sort {
        for (label, way) in [
            (tr::sort_asc(), Some(false)),
            (tr::sort_desc(), Some(true)),
            (tr::sort_none(), None),
        ] {
            let sort = sort.clone();
            menu = menu.item(
                menu_item(label)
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
            menu_item(tr::hide_col())
                .disabled(!hideable)
                .on_click(run(Box::new(move |app| {
                    app.desk.tables.set_hidden(table_key, key, true)
                }))),
        )
        .item(
            menu_item(tr::reset_width()).on_click(run(Box::new(move |app| {
                app.desk.tables.set_width(table_key, key, None)
            }))),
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
        menu_item(tr::reset_cols())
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

    #[test]
    fn the_least_important_columns_leave_first() {
        let prefs = TablePrefs::default();
        let at = |room| keys(&fit("t", &COLUMNS, &prefs, room));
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
        let shown = fit("t", &COLUMNS, &prefs, 600.);
        assert_eq!(keys(&shown), ["name", "pid", "rule"], "name always stays");
        assert_eq!(shown[1].col.width, Width::Fixed(90.));
    }

    #[test]
    fn rows_always_fill_the_table_and_never_overflow_it() {
        let mut prefs = TablePrefs::default();
        for key in ["name", "rule"] {
            prefs.set_width("t", key, Some(300));
        }
        let wide = fit("t", &COLUMNS, &prefs, 1200.);
        assert!(wide
            .iter()
            .any(|s| matches!(s.col.width, Width::Grow { min, .. } if min == 300.)));
        prefs.set_width("t", "name", Some(900));
        let tight = fit("t", &COLUMNS, &prefs, 500.);
        assert!(tight.iter().map(|s| least(s.col)).sum::<f32>() <= 500.);
    }

    #[test]
    fn an_edge_stops_at_the_narrowest_column_and_at_the_others_limit() {
        let drag = ColumnDrag {
            table: "t",
            column: "name",
            grab: px(100.),
            width: px(200.),
            slack: px(50.),
        };
        assert_eq!(drag.width_at(px(130.)), 230);
        assert_eq!(drag.width_at(px(900.)), 250);
        assert_eq!(drag.width_at(px(-900.)), 44);
    }
}
