//! The connections table on `widgets::dense_table` and `widgets::columns`:
//! a header with totals above the titles, virtual rows, and programs with
//! their connections folded below them.
use super::batch_bar::visible_ids;
use super::lines::{Line, Program};
use super::view::Focus;
use super::{common, display, picks, row_menu, tr, ConnSort, ConnStateFilter};
use crate::format::{format_bps, format_bytes};
use crate::i18n::desk;
use crate::ui::tokens::{CAPTION, TABLE_TOTALS_H};
use crate::ui::widgets::columns::{self, Choice, Column, Head, Natural, Shown, Table};
use crate::ui::widgets::dense_table::{self as dt, Col};
use crate::ui::{app_icons, app_names};
use crate::ui::{ProtoFilter, ProxyFilterApp};
use gpui_kit::component::{
    h_flex, menu::ContextMenuExt, theme::ActiveTheme, tooltip::Tooltip, Icon, IconName, Sizable,
    StyledExt,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfilter_core::{ConnectionRecord, ConnectionState, TransportProtocol};
use std::borrow::Cow;
use std::rc::Rc;

/// The table's name in the preferences file.
pub(in crate::ui) const KEY: &str = "conn";

const fn column(key: &'static str, col: Col, drop: u8) -> Column {
    Column { key, col, drop }
}

/// Who, where to, through what and how it is going stay longest; process
/// ids and bookkeeping step aside first when the window narrows.
const COLUMNS: [Column; 11] = [
    column("app", Col::grow_by(180., 2.4), 0),
    column("pid", Col::fixed(64.).end(), 9),
    column("target", Col::grow_by(130., 1.1), 0),
    column("proto", Col::fixed(88.), 4),
    column("rule", Col::grow_by(160., 1.9), 1),
    column("state", Col::fixed(100.), 2),
    column("down_rate", Col::fixed(106.).end(), 3),
    column("up_rate", Col::fixed(106.).end(), 5),
    column("down", Col::fixed(94.).end(), 6),
    column("up", Col::fixed(94.).end(), 8),
    column("time", Col::fixed(84.).end(), 7),
];

fn title(key: &str) -> &'static str {
    match key {
        "app" => tr::app(),
        "pid" => desk::col_pid(),
        "target" => tr::target(),
        "proto" => tr::col_protocol(),
        "rule" => tr::action_rule(),
        "state" => tr::col_state(),
        "down_rate" => desk::col_down_rate(),
        "up_rate" => desk::col_up_rate(),
        "down" => tr::col_down(),
        "up" => tr::col_up(),
        _ => tr::col_duration(),
    }
}

/// From this table width a host name is worth more than the last figures.
const HOSTS_WHOLE_FROM: f32 = 800.;
/// The widest the target column holds on to before others leave.
const HOSTS_HOLD: f32 = 250.;

/// The columns drawn in `room` logical pixels.
pub(super) fn shown(app: &ProxyFilterApp, room: f32, natural: &Natural) -> Vec<Shown> {
    columns::fit(KEY, &sized(room, natural), &app.desk.tables, room, natural)
}

/// [`COLUMNS`], with the target held wide enough for the listed host names
/// where there is room: rates and totals step aside before a name is cut.
fn sized(room: f32, natural: &Natural) -> [Column; 11] {
    let mut sized = COLUMNS;
    let wanted = natural.get("target").copied().unwrap_or(0.);
    if room >= HOSTS_WHOLE_FROM {
        for column in sized.iter_mut().filter(|c| c.key == "target") {
            column.col = Col::grow_by(wanted.clamp(130., HOSTS_HOLD), 1.1);
        }
    }
    sized
}

/// What the columns need to show the listed lines whole, cached across
/// hover/scroll redraws of the same snapshot and filter state.
pub(super) fn natural(
    app: &ProxyFilterApp,
    snap: &proxyfilter_core::TelemetrySnapshot,
    lines: &[Line],
    names: &display::ProxyNames,
    cx: &App,
) -> Natural {
    let key = super::view::NaturalKey {
        len: snap.recent_connections.len(),
        first_id: snap.recent_connections.first().map_or(0, |r| r.id),
        last_id: snap.recent_connections.last().map_or(0, |r| r.id),
        total_bytes: snap.total_down_bytes.saturating_add(snap.total_up_bytes),
        revision: app.core.config_revision(),
        grouped: app.conn_view.grouped,
        sort: app.conn_sort,
        sort_desc: app.conn_sort_desc,
        proto: app.proto_filter,
        state: app.conn_state_filter,
        search: app.conn_search.text(cx),
        content_w_bits: f32::from(app.content_w).to_bits(),
        open_count: app.conn_view.open.len(),
    };
    if let Some((cached_key, cached)) = app.conn_view.natural_cache.borrow().as_ref() {
        if *cached_key == key {
            return cached.clone();
        }
    }
    let rows = || {
        lines.iter().flat_map(|line| match line {
            Line::Program(program) => program.rows.iter().copied().take(1).collect(),
            Line::Conn { row, .. } => vec![*row],
        })
    };
    let mut natural = Natural::new();
    columns::titles(
        &mut natural,
        cx,
        COLUMNS.iter().map(|c| (c.key, title(c.key))),
    );
    // Tick, fold mark, icon and the count of a program's connections.
    columns::content(
        &mut natural,
        cx,
        "app",
        rows().map(|row| {
            let file = display::process_name(row);
            match app_names::friendly(&row.process_path) {
                Some(friendly) => Cow::Owned(format!("{friendly}  {file}")),
                None => Cow::Borrowed(file),
            }
        }),
        100.,
    );
    columns::content(
        &mut natural,
        cx,
        "target",
        rows().map(|row| Cow::Owned(display::endpoint(&row.dst_host, row.dst_port))),
        0.,
    );
    columns::content(
        &mut natural,
        cx,
        "rule",
        rows().map(|row| {
            let action = display::action_named(row, names);
            Cow::Owned(format!("{action} · {}", display::rule(row)))
        }),
        4.,
    );
    let settled = app.desk.steady(KEY, f32::from(app.content_w), natural);
    *app.conn_view.natural_cache.borrow_mut() = Some((key, settled.clone()));
    settled
}

pub(super) fn header(
    app: &ProxyFilterApp,
    shown: &[Shown],
    natural: &Natural,
    programs: Option<usize>,
    cx: &Context<ProxyFilterApp>,
) -> Div {
    let snap = super::shown_snapshot(app);
    let heads = shown
        .iter()
        .map(|column| {
            let sort = ConnSort::from_key(column.key);
            let figure = match column.key {
                "app" => Some(programs.unwrap_or(snap.active_connections).to_string()),
                "down_rate" => Some(format_bps(snap.current_down_bps)),
                "up_rate" => Some(format_bps(snap.current_up_bps)),
                "down" => Some(format_bytes(snap.total_down_bytes)),
                "up" => Some(format_bytes(snap.total_up_bytes)),
                _ => None,
            };
            let (filter, filtered) = match column.key {
                "proto" => (protocol_choices(app), app.proto_filter != ProtoFilter::All),
                "state" => (
                    state_choices(app),
                    app.conn_state_filter != ConnStateFilter::All,
                ),
                _ => (Vec::new(), false),
            };
            Head {
                figure: figure.map(Into::into),
                sorted: (app.conn_sort == sort).then_some(app.conn_sort_desc),
                held: app.conn_view.order_held(),
                click: Some(Rc::new(move |app| app.set_conn_sort(sort))),
                sort: Some(Rc::new(move |app, way| app.sort_connections(sort, way))),
                filter,
                filtered,
                ..Head::new(title(column.key))
            }
        })
        .collect();
    let table = Table::new(
        KEY,
        COLUMNS.map(|c| (c, title(c.key).into())).into(),
        &app.desk.tables,
    );
    columns::band(&table, shown, heads, TABLE_TOTALS_H, natural, app, cx)
}

fn state_choices(app: &ProxyFilterApp) -> Vec<Choice> {
    ConnStateFilter::ALL
        .into_iter()
        .map(|state| Choice {
            label: state.label().into(),
            on: app.conn_state_filter == state,
            pick: Rc::new(move |app, cx| {
                app.conn_state_filter = state;
                app.relist_connections(cx);
            }),
        })
        .collect()
}

fn protocol_choices(app: &ProxyFilterApp) -> Vec<Choice> {
    // Mixed never classifies QUIC. Only offer it for an explicit source label,
    // never by port. A previously selected filter can always be cleared.
    let quic = app.proto_filter == ProtoFilter::Quic
        || super::shown_snapshot(app)
            .recent_connections
            .iter()
            .any(|row| row.protocol == TransportProtocol::Quic);
    [
        (ProtoFilter::All, common::all()),
        (ProtoFilter::Tcp, common::transport(TransportProtocol::Tcp)),
        (ProtoFilter::Udp, common::transport(TransportProtocol::Udp)),
        (
            ProtoFilter::Quic,
            common::transport(TransportProtocol::Quic),
        ),
    ]
    .into_iter()
    .filter(|(proto, _)| quic || *proto != ProtoFilter::Quic)
    .map(|(proto, label)| Choice {
        label: label.into(),
        on: app.proto_filter == proto,
        pick: Rc::new(move |app, cx| {
            app.proto_filter = proto;
            app.relist_connections(cx);
        }),
    })
    .collect()
}

/// Lightweight index-based snapshot of filtered/sorted lines so `uniform_list`
/// renders visible rows in O(visible) without re-running `lines()`.
pub(super) enum LineRef {
    Program {
        key: String,
        row_indices: Vec<usize>,
        open: bool,
        speed: super::speeds::Speed,
        down: u64,
        up: u64,
        active: usize,
        routed: bool,
    },
    Conn {
        row_index: usize,
        child: bool,
    },
}

pub(super) fn snapshot_lines(
    snap: &proxyfilter_core::TelemetrySnapshot,
    lines: &[Line],
) -> Rc<Vec<LineRef>> {
    let by_id: std::collections::HashMap<u64, usize> = snap
        .recent_connections
        .iter()
        .enumerate()
        .map(|(ix, row)| (row.id, ix))
        .collect();
    let out = lines
        .iter()
        .filter_map(|line| match line {
            Line::Program(program) => {
                let row_indices: Vec<usize> = program
                    .rows
                    .iter()
                    .filter_map(|row| by_id.get(&row.id).copied())
                    .collect();
                if row_indices.is_empty() {
                    return None;
                }
                Some(LineRef::Program {
                    key: program.key.clone(),
                    row_indices,
                    open: program.open,
                    speed: program.speed,
                    down: program.down,
                    up: program.up,
                    active: program.active,
                    routed: program.routed,
                })
            }
            Line::Conn { row, child } => Some(LineRef::Conn {
                row_index: *by_id.get(&row.id)?,
                child: *child,
            }),
        })
        .collect();
    Rc::new(out)
}

pub(super) fn body(
    line_refs: Rc<Vec<LineRef>>,
    names: display::ProxyNames,
    shown: Vec<Shown>,
    scroll: &UniformListScrollHandle,
    cx: &Context<ProxyFilterApp>,
) -> Stateful<Div> {
    let count = line_refs.len();
    dt::rows("conn-rows", count, scroll, cx, move |this, range, _, cx| {
        let snap = super::shown_snapshot(this);
        range
            .filter_map(|ix| line_refs.get(ix))
            .filter_map(|line| match line {
                LineRef::Program {
                    key,
                    row_indices,
                    open,
                    speed,
                    down,
                    up,
                    active,
                    routed,
                } => {
                    let rows: Vec<&ConnectionRecord> = row_indices
                        .iter()
                        .filter_map(|&idx| snap.recent_connections.get(idx))
                        .collect();
                    if rows.is_empty() {
                        return None;
                    }
                    let program = Program {
                        key: key.clone(),
                        rows,
                        open: *open,
                        speed: *speed,
                        down: *down,
                        up: *up,
                        active: *active,
                        routed: *routed,
                    };
                    Some(program_row(this, &program, &shown, &names, cx))
                }
                LineRef::Conn { row_index, child } => {
                    let row = snap.recent_connections.get(*row_index)?;
                    Some(record(this, row, *child, &shown, &names, cx))
                }
            })
            .collect()
    })
    .id("conn-body")
}

/// Strength of the amber tint behind a speed: none below 1 KiB/s, full from
/// 10 MiB/s, and even steps in between for every tenfold.
fn heat(bps: u64) -> f32 {
    const LOW: f64 = 1024.;
    const HIGH: f64 = 10. * 1024. * 1024.;
    if (bps as f64) < LOW {
        return 0.;
    }
    let share = (bps as f64 / LOW).ln() / (HIGH / LOW).ln();
    0.06 + 0.28 * share.clamp(0., 1.) as f32
}

/// An amount; zero steps back so the busy rows stand out.
fn amount(text: String, value: u64, cx: &App) -> AnyElement {
    let theme = cx.theme();
    div()
        .text_color(if value == 0 {
            theme.muted_foreground.opacity(0.7)
        } else {
            theme.foreground
        })
        .child(text)
        .into_any_element()
}

fn quiet(text: impl Into<SharedString>, cx: &App) -> AnyElement {
    dt::muted(text, cx).into_any_element()
}

/// Put the cells of `shown` into a row, with the tint of the speed columns.
fn fill(
    mut line: Stateful<Div>,
    shown: &[Shown],
    speed: super::speeds::Speed,
    cx: &App,
    mut cell: impl FnMut(&str) -> AnyElement,
) -> Stateful<Div> {
    let amber = cx.theme().warning;
    for column in shown {
        let tint = match column.key {
            "down_rate" => heat(speed.down),
            "up_rate" => heat(speed.up),
            _ => 0.,
        };
        line = line.child(
            dt::cell(column.col)
                .when(tint > 0., |cell| cell.bg(amber.opacity(tint)))
                .child(cell(column.key)),
        );
    }
    line
}

/// One click handler for both kinds of lines.
fn click_line(
    focus: Focus,
) -> impl Fn(&mut ProxyFilterApp, &ClickEvent, &mut Context<ProxyFilterApp>) {
    move |this, event, cx| {
        let keys = event.modifiers();
        let from_menu = std::mem::take(&mut this.conn_view.menu_focus);
        if event.click_count() >= 2 {
            match &focus {
                Focus::Conn(_) => this.set_details(true),
                Focus::Program(key) => picks::fold(this, key),
            }
            this.conn_view.focus = Some(focus.clone());
        } else if let (Focus::Conn(id), true) = (&focus, keys.shift || keys.secondary(cx)) {
            let ordered = visible_ids(this, cx);
            this.conn_batch.toggle(*id, keys.shift, &ordered);
            this.conn_view.focus = Some(focus.clone());
            this.sync_conn_hold();
        } else if this.conn_view.focus.as_ref() == Some(&focus) && !from_menu {
            this.conn_view.focus = None;
        } else {
            if let Focus::Conn(id) = &focus {
                this.conn_batch.start_at(*id);
            }
            this.conn_view.focus = Some(focus.clone());
        }
        cx.notify();
    }
}

/// Pointer behaviour every line has: pick on click, menu on right click.
fn interactive(
    line: Stateful<Div>,
    focus: Focus,
    subject: row_menu::Subject,
    app: &ProxyFilterApp,
    cx: &Context<ProxyFilterApp>,
) -> AnyElement {
    let weak = cx.weak_entity();
    let click = click_line(focus.clone());
    let handle = app.conn_view.menu.clone();
    line.on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
        window.blur(cx);
        click(this, event, cx);
    }))
    .on_mouse_down(
        MouseButton::Right,
        cx.listener(move |this, _, _, cx| {
            row_menu::opened(this, focus.clone());
            cx.notify();
        }),
    )
    .context_menu(move |menu, _, cx| {
        *handle.borrow_mut() = Some(menu.focus_handle(cx));
        row_menu::build(menu, &weak, &subject)
    })
    .into_any_element()
}

/// How many different addresses and ports the connections go to.
fn target_count(rows: &[&ConnectionRecord]) -> usize {
    rows.iter()
        .map(|row| (row.dst_host.as_str(), row.dst_port))
        .collect::<std::collections::HashSet<_>>()
        .len()
}

/// The fold mark's width, kept empty on lines that have none so icons line up.
const FOLD_W: f32 = 18.;

/// A program with several connections: totals, and a click away from them.
fn program_row(
    app: &ProxyFilterApp,
    program: &Program,
    shown: &[Shown],
    names: &display::ProxyNames,
    cx: &Context<ProxyFilterApp>,
) -> AnyElement {
    let theme = cx.theme();
    let first = program.first();
    let name = display::process_name(first).to_owned();
    let count = program.rows.len();
    let focus = Focus::Program(program.key.clone());
    let selected = app.conn_view.focus.as_ref() == Some(&focus);
    let ticked = program
        .rows
        .iter()
        .filter(|row| app.conn_batch.is_selected(row.id))
        .count();
    let one_pid = program.rows.iter().all(|row| row.pid == first.pid);
    let (fold_key, tick_key) = (program.key.clone(), program.key.clone());
    let line = dt::row(
        SharedString::from(format!("conn-program-{}", program.key)),
        selected,
        false,
        cx,
    )
    .role(Role::Row)
    .aria_expanded(program.open)
    .aria_selected(selected)
    .aria_label(format!("{name} · {}", desk::count(count)));
    let line = fill(line, shown, program.speed, cx, |key| match key {
        "app" => h_flex()
            .min_w_0()
            .items_center()
            .gap_1p5()
            .child(
                div()
                    .id("program-tick")
                    .on_click(cx.listener({
                        let key = tick_key.clone();
                        move |this, _, _, cx| {
                            cx.stop_propagation();
                            picks::tick_program(this, &key, cx);
                        }
                    }))
                    .child(tick_box(ticked == count, cx)),
            )
            .child(
                div()
                    .id("program-fold")
                    .flex_shrink_0()
                    .size(px(FOLD_W))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(4.))
                    .text_color(theme.muted_foreground)
                    .hover(|s| s.bg(theme.foreground.opacity(0.08)))
                    .on_click(cx.listener({
                        let key = fold_key.clone();
                        move |this, _, _, cx| {
                            cx.stop_propagation();
                            picks::fold(this, &key);
                            cx.notify();
                        }
                    }))
                    .child(
                        Icon::new(if program.open {
                            IconName::ChevronDown
                        } else {
                            IconName::ChevronRight
                        })
                        .with_size(px(13.)),
                    ),
            )
            .child(app_icons::app_icon(
                &first.process_path,
                &first.process_name,
                16.,
                cx,
            ))
            .map(|cell| match app_names::friendly(&first.process_path) {
                Some(friendly) => cell
                    .child(app_names::name_span(friendly.to_string()).font_medium())
                    .child(count_pill(count, cx))
                    .child(app_names::file_tag(&name, cx)),
                None => cell
                    .child(clipped(name.clone()).font_medium())
                    .child(count_pill(count, cx)),
            })
            .into_any_element(),
        "pid" if one_pid && first.pid != 0 => quiet(first.pid.to_string(), cx),
        // What all of them share needs no unfolding to see; where they
        // differ, say so rather than leave the line blank.
        "proto" => {
            let shared = program
                .rows
                .iter()
                .all(|row| row.protocol == first.protocol);
            quiet(
                if shared {
                    common::transport(first.protocol)
                } else {
                    ""
                },
                cx,
            )
        }
        "target" => {
            let targets = target_count(&program.rows);
            let text = if targets == 1 {
                display::endpoint(&first.dst_host, first.dst_port)
            } else {
                tr::targets(targets)
            };
            endpoint_cell(&text)
                .text_color(theme.muted_foreground)
                .into_any_element()
        }
        "rule" => {
            let same_action = program
                .rows
                .iter()
                .all(|row| row.action_label == first.action_label);
            let same_rule = same_action
                && program
                    .rows
                    .iter()
                    .all(|row| row.rule_name == first.rule_name);
            let action = display::action_named(first, names);
            quiet(
                if same_rule {
                    format!("{action} · {}", display::rule(first))
                } else if same_action {
                    action
                } else {
                    tr::mixed_rules().to_owned()
                },
                cx,
            )
        }
        "state" if program.active > 0 => {
            state_text(ConnectionState::Active, Some(program.active), cx).into_any_element()
        }
        "state" if program.rows.iter().all(|row| row.state == first.state) => {
            state_text(first.state, Some(count), cx).into_any_element()
        }
        "down_rate" => amount(format_bps(program.speed.down), program.speed.down, cx),
        "up_rate" => amount(format_bps(program.speed.up), program.speed.up, cx),
        "down" => amount(format_bytes(program.down), program.down, cx),
        "up" => amount(format_bytes(program.up), program.up, cx),
        _ => div().into_any_element(),
    });
    let subject = row_menu::Subject::program(first, program.open);
    interactive(line, focus, subject, app, cx)
}

pub(in crate::ui) fn count_pill(count: usize, cx: &App) -> Div {
    let theme = cx.theme();
    div()
        .flex_shrink_0()
        .px_1p5()
        .rounded_full()
        .bg(theme.foreground.opacity(0.08))
        .text_size(CAPTION)
        .text_color(theme.muted_foreground)
        .child(count.to_string())
}

fn record(
    app: &ProxyFilterApp,
    row: &ConnectionRecord,
    child: bool,
    shown: &[Shown],
    names: &display::ProxyNames,
    cx: &Context<ProxyFilterApp>,
) -> AnyElement {
    let theme = cx.theme();
    let id = row.id;
    let focus = Focus::Conn(id);
    let selected = app.conn_view.focus.as_ref() == Some(&focus);
    let ticked = app.conn_batch.is_selected(id);
    let speed = app.conn_view.speed(id);
    let action = display::action_named(row, names);
    let line = dt::row(("conn-row", id), selected || ticked, false, cx)
        .role(Role::Row)
        .aria_selected(selected)
        .aria_label(format!(
            "{} · {} · {} · {} · {} · ↓ {} · ↑ {}",
            display::process_name(row),
            display::endpoint(&row.dst_host, row.dst_port),
            common::transport(row.protocol),
            action,
            display::state_label(row.state),
            format_bytes(row.down_bytes),
            format_bytes(row.up_bytes)
        ));
    let line = fill(line, shown, speed, cx, |key| match key {
        "app" => h_flex()
            .min_w_0()
            .items_center()
            .gap_1p5()
            .child(
                div()
                    .id("conn-tick")
                    .role(Role::CheckBox)
                    .aria_toggled(if ticked {
                        Toggled::True
                    } else {
                        Toggled::False
                    })
                    .aria_label(desk::k_tick())
                    // The box is small; its whole end of the cell counts.
                    .py_2()
                    .pr_1()
                    .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                        cx.stop_propagation();
                        let ordered = visible_ids(this, cx);
                        this.conn_batch
                            .toggle(id, event.modifiers().shift, &ordered);
                        this.sync_conn_hold();
                        cx.notify();
                    }))
                    .child(tick_box(ticked, cx)),
            )
            .when(app.conn_view.grouped, |cell| {
                // Connections under a program step in past its icon.
                let w = if child { 2. * FOLD_W } else { FOLD_W };
                cell.child(div().flex_shrink_0().w(px(w)))
            })
            .child(app_icons::app_icon(
                &row.process_path,
                &row.process_name,
                16.,
                cx,
            ))
            .map(|cell| {
                let file = display::process_name(row);
                match app_names::friendly(&row.process_path) {
                    Some(name) => cell
                        .child(
                            app_names::name_span(name.to_string())
                                .when(!child, |n| n.font_medium()),
                        )
                        // Under its program the file is already named above.
                        .when(!child, |cell| cell.child(app_names::file_tag(file, cx))),
                    None => cell.child(clipped(file.to_owned()).when(!child, |n| n.font_medium())),
                }
            })
            .into_any_element(),
        "pid" if row.pid != 0 => quiet(row.pid.to_string(), cx),
        "pid" => div().into_any_element(),
        "target" => {
            endpoint_cell(&display::endpoint(&row.dst_host, row.dst_port)).into_any_element()
        }
        "proto" => quiet(common::transport(row.protocol), cx),
        "rule" => h_flex()
            .id(("conn-rule", row.id as usize))
            .tooltip({
                let full = format!("{action} · {}", display::rule(row));
                move |window, cx| Tooltip::new(full.clone()).build(window, cx)
            })
            .min_w_0()
            .items_center()
            .gap_1()
            .child(
                div()
                    .flex_shrink_0()
                    .max_w_full()
                    .truncate()
                    .child(action.clone()),
            )
            .child(dt::muted(format!("· {}", display::rule(row)), cx))
            .into_any_element(),
        "state" => state_text(row.state, None, cx).into_any_element(),
        "down_rate" => amount(format_bps(speed.down), speed.down, cx),
        "up_rate" => amount(format_bps(speed.up), speed.up, cx),
        "down" => amount(format_bytes(row.down_bytes), row.down_bytes, cx),
        "up" => amount(format_bytes(row.up_bytes), row.up_bytes, cx),
        _ => div()
            .text_color(theme.muted_foreground)
            .child(display::elapsed(row.lifetime_ms))
            .into_any_element(),
    });
    interactive(line, focus, row_menu::Subject::connection(row), app, cx)
}

/// A state as a dot and a word, with how many share it on a program's line.
pub(super) fn state_text(state: ConnectionState, count: Option<usize>, cx: &App) -> Div {
    let theme = cx.theme();
    let color = match state {
        ConnectionState::Active => theme.success,
        ConnectionState::Closed => theme.muted_foreground,
        ConnectionState::Blocked => theme.warning,
        ConnectionState::Error => theme.danger,
    };
    let text = match count {
        Some(count) => format!("{} {count}", display::state_label(state)),
        None => display::state_label(state).to_owned(),
    };
    h_flex()
        .min_w_0()
        .items_center()
        .gap_1p5()
        .child(div().flex_shrink_0().size(px(6.)).rounded_full().bg(color))
        .child(
            div()
                .min_w_0()
                .truncate()
                .when(state == ConnectionState::Closed, |t| {
                    t.text_color(theme.muted_foreground)
                })
                .child(text),
        )
}

/// The row's selection state as a checkbox; the whole row is the click target.
pub(in crate::ui) fn tick_box(selected: bool, cx: &Context<ProxyFilterApp>) -> Div {
    let theme = cx.theme();
    div()
        .flex_none()
        .size(px(14.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(3.))
        .border_1()
        .map(|b| {
            if selected {
                b.bg(theme.primary)
                    .border_color(theme.primary)
                    .text_color(theme.primary_foreground)
                    .child(Icon::new(IconName::Check).with_size(px(10.)))
            } else {
                b.border_color(theme.input)
            }
        })
}

/// An address with its port: when space runs out the host is shortened and
/// the port stays whole, so two nodes on one host remain distinguishable.
pub(in crate::ui) fn endpoint_cell(text: &str) -> Div {
    let split = text.rsplit_once(':').filter(|(host, port)| {
        !host.is_empty()
            && !port.is_empty()
            && port.len() <= 5
            && port.bytes().all(|b| b.is_ascii_digit())
            && (!host.contains(':') || host.ends_with(']'))
    });
    match split {
        Some((host, port)) => div()
            .flex()
            .min_w_0()
            .child(clipped(host.to_owned()))
            .child(div().flex_shrink_0().child(format!(":{port}"))),
        None => clipped(text.to_owned()),
    }
}

pub(in crate::ui) fn clipped(value: impl Into<SharedString>) -> Div {
    div()
        .min_w_0()
        .truncate()
        .text_ellipsis_middle()
        .child(value.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::table_prefs::TablePrefs;
    use crate::ui::widgets::dense_table::Width;
    use core::prelude::v1::test;

    #[test]
    fn long_host_names_push_out_figures_before_they_are_cut() {
        let natural = Natural::from([("target", 290.)]);
        let fit = |room| {
            let columns = sized(room, &natural);
            columns::fit(KEY, &columns, &TablePrefs::default(), room, &natural)
        };
        let shown = fit(900.);
        let width = |key| shown.iter().find(|c| c.key == key).map(|c| c.col.width);
        assert!(
            matches!(width("target"), Some(Width::Grow { min, .. }) if min >= HOSTS_HOLD),
            "{shown:?}"
        );
        assert!(width("up_rate").is_none(), "{shown:?}");
        assert!(width("rule").is_some() && width("state").is_some());
        // A narrow table keeps its usual columns.
        assert_eq!(fit(770.).len(), 6);
    }

    #[test]
    fn a_narrow_window_keeps_who_where_and_how() {
        let keys = |room| -> Vec<&str> {
            columns::fit(KEY, &COLUMNS, &TablePrefs::default(), room, &Natural::new())
                .iter()
                .map(|c| c.key)
                .collect()
        };
        assert_eq!(keys(1240.).len(), COLUMNS.len());
        assert_eq!(keys(570.), ["app", "target", "rule", "state"]);
        assert_eq!(
            keys(770.),
            ["app", "target", "proto", "rule", "state", "down_rate"]
        );
    }

    #[test]
    fn every_column_sorts_and_has_a_title() {
        for column in COLUMNS {
            assert_eq!(ConnSort::from_key(column.key).key(), Some(column.key));
            assert!(!title(column.key).is_empty());
        }
    }

    #[test]
    fn the_tint_grows_with_the_order_of_magnitude() {
        assert_eq!(heat(0), 0.);
        assert_eq!(heat(1000), 0.);
        assert!(heat(2048) < heat(200 * 1024) && heat(200 * 1024) < heat(5 << 20));
        assert!((heat(1 << 40) - 0.34).abs() < 0.001);
    }
}
