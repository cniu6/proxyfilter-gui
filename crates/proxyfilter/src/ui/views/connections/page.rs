//! The Connections page: the overview band where there is room for it, then
//! the table straight away. Filters sit in its header, the search in the
//! title bar, and the actions for ticked rows appear only while there are any.
use super::lines::{lines, Line};
use super::view::Focus;
use super::{detail, display, shown_snapshot, table, tr, visible};
use crate::i18n::logs as copy_tr;
use crate::ui::app_icons;
use crate::ui::components::{card, hint, mono_box, section_header};
use crate::ui::prefs::BandMode;
use crate::ui::tokens;
use crate::ui::views::overview::band;
use crate::ui::widgets::control::ControlExt;
use crate::ui::widgets::{columns, dense_table, hold::pointer_watch, side_panel::GAP};
use crate::ui::ProxyFilterApp;
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::{button::Button, h_flex, v_flex, Disableable};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

/// From this page width the details sit beside the table.
const BESIDE_FROM: Pixels = px(900.);

pub fn render(app: &ProxyFilterApp, cx: &mut Context<ProxyFilterApp>) -> impl IntoElement {
    let snap = shown_snapshot(app);
    for rec in &snap.recent_connections {
        app_icons::warm_name_index(&rec.process_name, &rec.process_path);
    }
    let direct_details = app
        .core
        .config
        .read()
        .advanced_protection
        .handle_direct_connections;
    let banded = match app.desk.band {
        BandMode::Always => app.tables_fill(),
        BandMode::Never => false,
        BandMode::Auto => app.tables_fill() && !app.cramped,
    };
    let body = if app.conn_view.history {
        super::history::render(app, cx)
    } else if app.conn_view.log {
        log(app, cx)
    } else {
        list(app, direct_details, cx)
    };
    v_flex()
        .flex_1()
        .min_h_0()
        .gap(GAP)
        .when(banded, |page| page.child(band::render(app, cx)))
        .when(!direct_details, |page| {
            page.child(hint(tr::private_direct(), cx))
        })
        .child(body)
        // Below the list, so ticking the first row never moves the others
        // under the pointer: a Shift-click right after lands where it looks.
        .children(super::batch_bar::render(app, cx))
}

fn log(app: &ProxyFilterApp, cx: &mut Context<ProxyFilterApp>) -> AnyElement {
    let lines = display::logs(&visible(app, cx), &super::proxy_names(app));
    let text = lines.join("\n");
    let copy = Button::new("copy-connection-log")
        .icon(AssetIcon::Copy)
        .text_label(copy_tr::copy_all())
        .disabled(lines.is_empty())
        .on_click(cx.listener(move |this, _, _, cx| this.copy_redacted(&text, cx)));
    card(cx)
        .flex_1()
        .min_h_0()
        .when(!app.tables_fill(), |c| {
            c.flex_none().h(tokens::SCROLLED_TABLE_H)
        })
        .child(section_header(
            tr::logs(),
            tr::log_limit(lines.len()),
            Some(copy.into_any_element()),
            cx,
        ))
        .child(mono_box(lines, tr::no_logs(), cx))
        .into_any_element()
}

fn list(
    app: &ProxyFilterApp,
    direct_details: bool,
    cx: &mut Context<ProxyFilterApp>,
) -> AnyElement {
    let snap = shown_snapshot(app);
    let names = super::proxy_names(app);
    let lines = lines(app, cx);
    let listed: usize = lines
        .iter()
        .map(|line| match line {
            Line::Program(program) => program.rows.len(),
            Line::Conn { child: false, .. } => 1,
            Line::Conn { child: true, .. } => 0,
        })
        .sum();
    let beside = app.content_w >= BESIDE_FROM;
    let details = app
        .conn_view
        .focus
        .as_ref()
        .filter(|_| app.desk.details && !app.conn_view.menu_focus)
        .and_then(|focus| {
            let line = lines.iter().find(|line| line.focus() == *focus)?;
            Some(match (line, focus) {
                (Line::Program(program), Focus::Program(_)) => {
                    detail::program(app, program, beside, cx)
                }
                (Line::Conn { row, .. }, _) => detail::connection(app, row, beside, &names, cx),
                _ => return None,
            })
        });
    let panel = if beside && details.is_some() {
        app.desk.details_width() + GAP
    } else {
        px(0.)
    };
    // The frame's border and the selection rail take four pixels.
    let room = f32::from(app.content_w - panel) - columns::FRAME;
    let natural = table::natural(app, snap, &lines, &names, cx);
    let shown = table::shown(app, room, &natural);
    let footer = dense_table::footer(
        tr::totals(
            snap.active_connections,
            snap.closed_connections,
            snap.blocked_connections,
            snap.error_connections,
        ),
        format!(
            "{} · {}",
            tr::snapshot(listed, snap.recent_connections.len()),
            tr::auto_clean_hint()
        ),
        cx,
    );
    let frame = dense_table::frame(cx)
        .min_h(px(120.))
        .when(!app.tables_fill(), |t| {
            t.flex_none().h(tokens::SCROLLED_TABLE_H)
        });
    // Always there, so a filter that leaves nothing can be taken back.
    let programs = app.conn_view.grouped.then(|| {
        lines
            .iter()
            .filter(|line| !matches!(line, Line::Conn { child: true, .. }))
            .count()
    });
    let header = table::header(app, &shown, &natural, programs, cx);
    let needed = columns::span(&shown) + columns::FRAME;
    // While the pointer is on the table rows keep their places; see `view`.
    let weak = cx.weak_entity();
    let table = if lines.is_empty() {
        let (title, detail) = if !snap.recent_connections.is_empty() {
            (tr::no_matches(), tr::change_filter())
        } else if !direct_details {
            (tr::no_details(), tr::hidden())
        } else {
            (tr::empty(), crate::ui::views::overview::idle_hint(app).1)
        };
        frame.child(dense_table::sideways(
            "conn-across",
            (needed, room + columns::FRAME),
            &app.desk.across(table::KEY),
            None,
            tokens::TABLE_TOTALS_H,
            header,
            dense_table::empty(title, detail, None, cx),
        ))
    } else {
        let line_refs = table::snapshot_lines(snap, &lines);
        frame.child(dense_table::sideways(
            "conn-across",
            (needed, room + columns::FRAME),
            &app.desk.across(table::KEY),
            Some(&app.conn_scroll),
            tokens::TABLE_TOTALS_H,
            header,
            table::body(line_refs, names, shown, &app.conn_scroll, cx),
        ))
    }
    .child(footer)
    .child(pointer_watch(app.conn_view.hovered, move |inside, cx| {
        let _ = weak.update(cx, |this, cx| {
            this.hover_connections(inside, cx);
            cx.notify();
        });
    }));
    let both = if beside { h_flex() } else { v_flex() };
    both.flex_1()
        .min_h_0()
        .items_stretch()
        .gap(GAP)
        .child(table)
        .children(details)
        .into_any_element()
}
