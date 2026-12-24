//! Bounded dense table and detail card. The body has a fixed height because
//! the tools page owns a vertical scroll container; `flex_1` alone collapses
//! the virtual list there. Rows use a structured socket key, never the visible
//! array position.
use super::{model, tr};
use crate::ui::components::{card, section_header};
use crate::ui::tokens::{BODY, CAPTION};
use crate::ui::views::connections::table::endpoint_cell;
use crate::ui::widgets::control::ControlExt;
use crate::ui::widgets::dense_table::{self as dt};
use crate::ui::widgets::hold::pointer_watch;
use crate::ui::widgets::pill::semantic_badge;
use crate::ui::ProxyFilterApp;
use gpui_kit::component::button::Button;
use gpui_kit::component::{h_flex, theme::ActiveTheme, v_flex, IconName};
use gpui_kit::*;

const COLS: [dt::Col; 6] = [
    dt::Col::grow_by(150., 1.3),
    dt::Col::grow_by(150., 1.3),
    dt::Col::grow_by(130., 1.2),
    dt::Col::fixed(72.).end(),
    dt::Col::fixed(78.),
    dt::Col::fixed(100.),
];

fn columns(compact: bool) -> &'static [dt::Col] {
    const SMALL: [dt::Col; 6] = [
        dt::Col::grow(98.),
        dt::Col::grow(98.),
        dt::Col::grow(92.),
        dt::Col::fixed(69.).end(),
        dt::Col::fixed(73.),
        dt::Col::fixed(96.),
    ];
    if compact {
        &SMALL
    } else {
        &COLS
    }
}

pub(in crate::ui) fn section(
    rows: std::rc::Rc<Vec<model::Row>>,
    height: Pixels,
    app: &ProxyFilterApp,
    cx: &mut Context<ProxyFilterApp>,
) -> Div {
    let selected = app.port_lookup.detail.borrow();
    let detail = selected
        .as_ref()
        .and_then(|id| rows.iter().find(|row| row.id == *id));
    let total = app
        .port_lookup
        .snapshot
        .as_ref()
        .map_or(0, |t| t.items.len());
    let footer = dt::footer(tr::row_count(rows.len(), total), tr::snapshot_note(), cx);
    let mut frame = dt::frame(cx)
        .flex_none()
        .h(height)
        .min_h(height)
        .child(header(app, cx));
    if rows.is_empty() {
        frame = frame.child(dt::empty(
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
        ));
    } else if rows.len() <= 4 {
        frame = frame.child(
            v_flex()
                .flex_1()
                .py_1()
                .children(rows.iter().map(|row| record(row, rows.clone(), app, cx))),
        );
    } else {
        frame = frame.child(body(rows.clone(), app, cx).flex_none().h(height
            - crate::ui::tokens::TABLE_HEADER_H
            - crate::ui::tokens::TABLE_FOOTER_H
            - px(2.)));
    }
    let mut view = v_flex().w_full().min_w_0().flex_shrink_0().gap_2p5();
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
    view = view.child(frame.child(footer).child(watch));
    if let Some(row) = detail {
        view = view.child(detail_card(row, app, cx));
    }
    view
}

fn header(app: &ProxyFilterApp, cx: &Context<ProxyFilterApp>) -> Div {
    let labels = model::SortColumn::ALL
        .into_iter()
        .map(|col| {
            dt::sort_label(
                ("port-sort", col as usize),
                col.label(),
                app.port_lookup.sort == col,
                app.port_lookup.sort_desc,
                cx.listener(move |this, _, _, cx| {
                    this.port_lookup.release_order();
                    if this.port_lookup.sort == col {
                        this.port_lookup.sort_desc = !this.port_lookup.sort_desc;
                    } else {
                        this.port_lookup.sort = col;
                        this.port_lookup.sort_desc = false;
                    }
                    cx.notify();
                }),
                cx,
            )
        })
        .collect();
    dt::header(columns(app.compact), labels, cx)
}

fn body(
    rows: std::rc::Rc<Vec<model::Row>>,
    app: &ProxyFilterApp,
    cx: &Context<ProxyFilterApp>,
) -> Div {
    dt::body(
        "port-rows",
        rows.len(),
        app.port_lookup.scroll(),
        cx,
        move |this, range, _, cx| {
            range
                .filter_map(|ix| rows.get(ix))
                .map(|row| record(row, rows.clone(), this, cx).into_any_element())
                .collect()
        },
    )
}

fn record(
    row: &model::Row,
    rows: std::rc::Rc<Vec<model::Row>>,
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
    for (col, cell) in columns(app.compact).iter().zip(cells) {
        line = line.child(dt::cell(*col).child(cell));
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
