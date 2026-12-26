//! Dense socket table and detail panel. Fills the viewport when
//! `tables_fill()` is true, or falls back to a fixed height on compact/short
//! windows. Rows use a structured socket key, never the visible array position.
use super::{model, tr};
use crate::ui::components::{card, section_header};
use crate::ui::tokens::{BODY, CAPTION};
use crate::ui::views::connections::table::endpoint_cell;
use crate::ui::widgets::columns::{self, Column, Head, Natural, Shown, Table};
use crate::ui::widgets::control::ControlExt;
use crate::ui::widgets::dense_table::{self as dt};
use crate::ui::widgets::hold::pointer_watch;
use crate::ui::widgets::pill::semantic_badge;
use crate::ui::widgets::side_panel;
use crate::ui::ProxyFilterApp;
use gpui_kit::base::ElementExt;
use gpui_kit::component::button::Button;
use gpui_kit::component::{h_flex, theme::ActiveTheme, v_flex, IconName};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::borrow::Cow;

/// The table's name in the preferences file.
const KEY: &str = "ports_in_use";

/// From this page width the detail card sits beside the table.
const BESIDE_FROM: Pixels = px(900.);

const fn column(key: &'static str, col: dt::Col, drop: u8) -> Column {
    Column { key, col, drop }
}

const COLUMNS: [Column; 6] = [
    column("local", dt::Col::grow_by(150., 1.3), 0),
    column("remote", dt::Col::grow_by(150., 1.3), 3),
    column("process", dt::Col::grow_by(130., 1.2), 0),
    column("pid", dt::Col::fixed(72.).end(), 4),
    column("protocol", dt::Col::fixed(78.), 5),
    column("state", dt::Col::fixed(100.), 2),
];

/// The same columns with less to spare, for a narrow window.
const SMALL: [Column; 6] = [
    column("local", dt::Col::grow(98.), 0),
    column("remote", dt::Col::grow(98.), 3),
    column("process", dt::Col::grow(92.), 0),
    column("pid", dt::Col::fixed(69.).end(), 4),
    column("protocol", dt::Col::fixed(73.), 5),
    column("state", dt::Col::fixed(96.), 2),
];

/// What the columns need to show `rows` whole.
fn natural(rows: &[model::Row], cx: &App) -> Natural {
    let mut natural = Natural::new();
    let titles = COLUMNS
        .iter()
        .zip(model::SortColumn::ALL)
        .map(|(c, sort)| (c.key, sort.label()));
    columns::titles(&mut natural, cx, titles);
    columns::content(
        &mut natural,
        cx,
        "local",
        rows.iter().map(|r| Cow::Borrowed(r.local.as_str())),
        0.,
    );
    columns::content(
        &mut natural,
        cx,
        "remote",
        rows.iter().map(|r| Cow::Borrowed(r.remote.as_str())),
        0.,
    );
    // The icon before the name.
    columns::content(
        &mut natural,
        cx,
        "process",
        rows.iter().map(|r| Cow::Borrowed(r.process_label())),
        22.,
    );
    natural
}

/// The values of one row, in the order of [`COLUMNS`].
fn shown_cells(shown: &[Shown], cells: [AnyElement; 6]) -> Vec<(Shown, AnyElement)> {
    let mut cells: Vec<Option<AnyElement>> = cells.into_iter().map(Some).collect();
    shown
        .iter()
        .filter_map(|column| {
            let ix = COLUMNS.iter().position(|c| c.key == column.key)?;
            Some((*column, cells[ix].take()?))
        })
        .collect()
}

pub(in crate::ui) fn section(
    rows: std::rc::Rc<Vec<model::Row>>,
    app: &ProxyFilterApp,
    cx: &mut Context<ProxyFilterApp>,
) -> Div {
    let selected = app.port_lookup.detail.borrow();
    let detail = selected
        .as_ref()
        .and_then(|id| rows.iter().find(|row| row.id == *id));
    let beside = app.tables_fill() && app.content_w >= BESIDE_FROM;
    let panel = if beside && detail.is_some() {
        app.desk.details_width() + side_panel::GAP
    } else {
        px(0.)
    };
    let total = app
        .port_lookup
        .snapshot
        .as_ref()
        .map_or(0, |t| t.items.len());
    let footer = dt::footer(tr::row_count(rows.len(), total), tr::snapshot_note(), cx);
    let columns_here = if app.compact { &SMALL } else { &COLUMNS };
    let room = (f32::from((app.content_w - panel).max(px(0.))) - columns::FRAME).max(0.);
    let natural = natural(&rows, cx);
    let shown = std::rc::Rc::new(columns::fit(
        KEY,
        columns_here,
        &app.desk.tables,
        room,
        &natural,
    ));
    let head = header(app, &shown, &natural, cx);
    let sizes = (
        columns::span(&shown) + columns::FRAME,
        room + columns::FRAME,
    );
    let across = app.desk.across(KEY);
    let frame = dt::frame(cx).min_h(px(160.)).when(!app.tables_fill(), |t| {
        t.flex_none().h(crate::ui::tokens::SCROLLED_TABLE_H)
    });
    let mut down = None;
    let body_el;
    if rows.is_empty() {
        body_el = dt::empty(
            if app.port_lookup.error.is_some() {
                tr::unavailable()
            } else {
                tr::no_matches()
            },
            if app.port_lookup.loading() {
                tr::waiting()
            } else if let Some(error) = app.port_lookup.error {
                error.label()
            } else {
                tr::readonly_note()
            },
            None,
            cx,
        )
        .into_any_element();
    } else if rows.len() <= 4 {
        body_el = v_flex()
            .flex_1()
            .min_h_0()
            .py_1()
            .children(
                rows.iter()
                    .map(|row| record(row, rows.clone(), &shown, app, cx)),
            )
            .into_any_element();
    } else {
        down = Some(app.port_lookup.scroll());
        body_el = body(rows.clone(), shown.clone(), app, cx).into_any_element();
    }
    let frame = frame
        .child(dt::sideways(
            "ports-across",
            sizes,
            &across,
            down,
            crate::ui::tokens::TABLE_HEADER_H,
            head,
            body_el,
        ))
        .on_prepaint(app.desk.record_room(KEY));
    // While the pointer is on the table rows keep their places.
    let weak = cx.weak_entity();
    let watch = pointer_watch(app.port_lookup.hovered(), move |inside, cx| {
        let _ = weak.update(cx, |this, cx| {
            this.port_lookup.hovered = inside;
            if !inside {
                this.port_lookup.release_order();
            } else if this.desk.hold_order {
                this.port_lookup.hold_order(cx);
            }
            cx.notify();
        });
    });
    let table_box = frame.child(footer).child(watch);
    if beside {
        if let Some(row) = detail {
            let details = div()
                .id("port-details")
                .size_full()
                .overflow_y_scroll()
                .child(detail_card(row, app, cx).min_h_full());
            return h_flex()
                .w_full()
                .min_w_0()
                .flex_1()
                .min_h_0()
                .items_stretch()
                .gap(side_panel::GAP)
                .child(table_box)
                .child(side_panel::beside(app, details, cx));
        }
    }
    let mut view = v_flex()
        .w_full()
        .min_w_0()
        .when(app.tables_fill(), |v| v.flex_1().min_h_0())
        .when(!app.tables_fill(), |v| v.flex_shrink_0())
        .gap_2p5()
        .child(table_box);
    if let Some(row) = detail {
        view = view.child(detail_card(row, app, cx));
    }
    view
}

fn header(
    app: &ProxyFilterApp,
    shown: &[Shown],
    natural: &Natural,
    cx: &Context<ProxyFilterApp>,
) -> Div {
    let heads = shown
        .iter()
        .map(|column| {
            let ix = COLUMNS.iter().position(|c| c.key == column.key);
            let col = model::SortColumn::ALL[ix.unwrap_or(0)];
            let active = app.port_lookup.sort == col;
            let mut head = Head::new(col.label());
            head.sorted = active.then_some(app.port_lookup.sort_desc);
            head.held = active && app.port_lookup.order_held();
            head.click = Some(std::rc::Rc::new(move |this: &mut ProxyFilterApp| {
                this.port_lookup.release_order();
                if this.port_lookup.sort == col {
                    this.port_lookup.sort_desc = !this.port_lookup.sort_desc;
                } else {
                    this.port_lookup.sort = col;
                    this.port_lookup.sort_desc = false;
                }
            }));
            head.sort = Some(std::rc::Rc::new(move |this: &mut ProxyFilterApp, desc| {
                this.port_lookup.release_order();
                this.port_lookup.sort = desc.map_or(model::SortColumn::Local, |_| col);
                this.port_lookup.sort_desc = desc.unwrap_or(false);
            }));
            head
        })
        .collect();
    let all = COLUMNS
        .iter()
        .zip(model::SortColumn::ALL)
        .map(|(c, sort)| (*c, sort.label().into()))
        .collect();
    let layout = Table::new(KEY, all, &app.desk.tables);
    columns::band(
        &layout,
        shown,
        heads,
        crate::ui::tokens::TABLE_HEADER_H,
        natural,
        app,
        cx,
    )
}

fn body(
    rows: std::rc::Rc<Vec<model::Row>>,
    shown: std::rc::Rc<Vec<Shown>>,
    app: &ProxyFilterApp,
    cx: &Context<ProxyFilterApp>,
) -> Div {
    dt::rows(
        "port-rows",
        rows.len(),
        app.port_lookup.scroll(),
        cx,
        move |this, range, _, cx| {
            range
                .filter_map(|ix| rows.get(ix))
                .map(|row| record(row, rows.clone(), &shown, this, cx).into_any_element())
                .collect()
        },
    )
}

fn record(
    row: &model::Row,
    rows: std::rc::Rc<Vec<model::Row>>,
    shown: &[Shown],
    app: &ProxyFilterApp,
    cx: &Context<ProxyFilterApp>,
) -> Stateful<Div> {
    let theme = cx.theme().clone();
    let id = row.id.clone();
    let selected = app.port_lookup.selected.borrow().contains(&row.id);
    let detail = app.port_lookup.detail.borrow().as_ref() == Some(&row.id);
    let process = row.process_label().to_owned();
    let cells: [AnyElement; 6] = [
        // The port stays whole however short the address gets.
        endpoint_cell(&row.local).into_any_element(),
        endpoint_cell(if row.remote.is_empty() {
            "-"
        } else {
            &row.remote
        })
        .into_any_element(),
        h_flex()
            .min_w_0()
            .items_center()
            .gap_1p5()
            .child(process_icon(row, app, cx))
            .child(clipped(&process))
            .into_any_element(),
        clipped(&row.id.pid.to_string()).into_any_element(),
        semantic_badge(row.protocol().label(), theme.link, cx).into_any_element(),
        semantic_badge(
            model::role_text(row.protocol(), row.state()),
            state_accent(row.state(), cx),
            cx,
        )
        .into_any_element(),
    ];
    let mut line = dt::row(id.element_id(), selected || detail, false, cx)
        .tab_index(0)
        .role(Role::CheckBox)
        .aria_label(format!(
            "{} · {} · {} · {} · {} · PID {}",
            row.local,
            row.remote,
            row.protocol().label(),
            process,
            row.role(),
            row.id.pid
        ))
        .aria_toggled(if selected {
            Toggled::True
        } else {
            Toggled::False
        })
        .aria_expanded(detail)
        .focus_visible(|style| style.border_1().border_color(theme.primary))
        .cursor_pointer()
        .on_click(cx.listener(
            move |this: &mut ProxyFilterApp, event: &ClickEvent, _, cx| {
                this.port_lookup
                    .toggle_selected(id.clone(), event.modifiers().shift, &rows);
                cx.notify();
            },
        ));
    for (column, cell) in shown_cells(shown, cells) {
        line = line.child(dt::cell(column.col).child(cell));
    }
    line
}

fn state_accent(state: Option<u8>, cx: &App) -> Hsla {
    let theme = cx.theme();
    match state {
        Some(0) => theme.primary,
        Some(2) => theme.success,
        Some(1) => theme.warning,
        _ => theme.muted_foreground,
    }
}

fn clipped(text: &str) -> Div {
    div().min_w_0().truncate().child(text.to_owned())
}

fn process_icon(row: &model::Row, app: &ProxyFilterApp, cx: &App) -> AnyElement {
    let image = app
        .port_lookup
        .icons
        .get(&row.id.process)
        .cloned()
        .flatten();
    crate::ui::app_icons::icon_image(image, 16., cx)
}

fn detail_card(row: &model::Row, app: &ProxyFilterApp, cx: &Context<ProxyFilterApp>) -> Div {
    let theme = cx.theme();
    let fields = [
        (tr::col_local(), row.local.clone()),
        (
            tr::col_remote(),
            if row.remote.is_empty() {
                "-".to_owned()
            } else {
                row.remote.clone()
            },
        ),
        (tr::col_pid(), row.id.pid.to_string()),
        (tr::col_protocol(), row.protocol().label().to_owned()),
        (tr::col_state(), model::state_label(row.state())),
    ];
    let owner = h_flex()
        .gap_1p5()
        .items_center()
        .child(
            div()
                .w(px(92.))
                .flex_shrink_0()
                .text_size(CAPTION)
                .text_color(theme.muted_foreground)
                .child(tr::col_process()),
        )
        .child(process_icon(row, app, cx))
        .child(
            div()
                .min_w_0()
                .text_size(BODY)
                .child(row.process_label().to_owned()),
        );
    let list = fields
        .into_iter()
        .fold(v_flex().gap_1().child(owner), |col, (key, value)| {
            col.child(
                h_flex()
                    .min_w_0()
                    .items_start()
                    .gap_2()
                    .child(
                        div()
                            .w(px(92.))
                            .flex_shrink_0()
                            .text_size(CAPTION)
                            .text_color(theme.muted_foreground)
                            .child(crate::ui::widgets::label::label(key)),
                    )
                    .child(div().min_w_0().text_size(BODY).child(value)),
            )
        });
    card(cx)
        .w_full()
        .flex_shrink_0()
        .child(section_header(
            tr::details(),
            tr::readonly_note(),
            Some(
                Button::new("port-detail-close")
                    .icon(IconName::CircleX)
                    .text_label(tr::close_details())
                    .on_click(cx.listener(|this, _, _, cx| {
                        *this.port_lookup.detail.borrow_mut() = None;
                        cx.notify();
                    }))
                    .into_any_element(),
            ),
            cx,
        ))
        .child(list)
}
