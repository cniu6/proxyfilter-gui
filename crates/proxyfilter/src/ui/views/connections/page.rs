//! The Connections page: a single toolbar card, then the dense table (or the
//! text log), so the toolbar stays put and only the rows scroll.
use super::{display, live_selection, shown_snapshot, table, tr, visible, ConnStateFilter};
use crate::format::{format_bps, format_bytes};
use crate::i18n::common;
use crate::ui::app_icons;
use crate::ui::components::{card, hint, mono_box, section_header};
use crate::ui::palette;
use crate::ui::tokens::{BADGE_TEXT, SECTION_TITLE};
use crate::ui::widgets::control::{search_input, ControlExt};
use crate::ui::widgets::{dense_table, segmented};
use crate::ui::{ProtoFilter, ProxyFilterApp};
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex,
    theme::ActiveTheme,
    v_flex, IconName, StyledExt,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfilter_core::TransportProtocol;

pub fn render(app: &ProxyFilterApp, cx: &mut Context<ProxyFilterApp>) -> impl IntoElement {
    let snap = shown_snapshot(app);
    for rec in &snap.recent_connections {
        app_icons::warm_name_index(&rec.process_name, &rec.process_path);
    }
    let rows = visible(app, cx);
    let selected = live_selection(app.conn_selected, &rows);
    let direct_details = app
        .core
        .config
        .read()
        .advanced_protection
        .handle_direct_connections;
    let footer = dense_table::footer(
        tr::summary_footer(
            snap.active_connections,
            format_bps(snap.current_down_bps),
            format_bps(snap.current_up_bps),
            format_bytes(snap.total_down_bytes),
            format_bytes(snap.total_up_bytes),
        ),
        tr::snapshot(rows.len(), snap.recent_connections.len()),
        cx,
    );

    let body = if app.conn_logs {
        let lines = display::logs(&rows, &super::proxy_names(app));
        card(cx)
            .flex_1()
            .min_h_0()
            .child(section_header(
                tr::logs(),
                tr::log_limit(lines.len()),
                None,
                cx,
            ))
            .child(mono_box(lines, tr::no_logs(), cx))
            .into_any_element()
    } else if rows.is_empty() {
        let (title, detail) = if !snap.recent_connections.is_empty() {
            (tr::no_matches(), tr::change_filter())
        } else if !direct_details {
            (tr::no_details(), tr::hidden())
        } else {
            (tr::empty(), crate::ui::views::overview::idle_hint(app).1)
        };
        dense_table::frame(cx)
            .child(dense_table::empty(title, detail, None, cx))
            .child(footer)
            .into_any_element()
    } else {
        let detail = selected
            .and_then(|id| rows.iter().find(|row| row.id == id))
            .map(|row| table::detail_panel(row, app.wide, &super::proxy_names(app), cx));
        let table = dense_table::frame(cx)
            .min_h(px(104.))
            .when(!app.tables_fill(), |t| {
                t.flex_none().h(crate::ui::tokens::SCROLLED_TABLE_H)
            })
            .child(table::header(
                app.conn_sort,
                app.conn_sort_desc,
                app.compact,
                cx,
            ))
            .child(table::body(rows.len(), &app.conn_scroll, cx))
            .child(footer);
        match detail {
            Some(panel) if app.wide => h_flex()
                .flex_1()
                .min_h_0()
                .items_stretch()
                .gap_2p5()
                .child(table)
                .child(panel)
                .into_any_element(),
            Some(panel) => v_flex()
                .flex_1()
                .min_h_0()
                .gap_2p5()
                .child(table)
                .child(panel)
                .into_any_element(),
            None => table.into_any_element(),
        }
    };

    v_flex()
        .flex_1()
        .min_h_0()
        .gap_2p5()
        .child(toolbar(app, direct_details, cx))
        .child(super::batch_bar::render(app, cx))
        .child(body)
}

fn toolbar(app: &ProxyFilterApp, direct_details: bool, cx: &Context<ProxyFilterApp>) -> Div {
    let snap = shown_snapshot(app);
    let theme = cx.theme();
    let paused = app.conn_paused;
    let pause = Button::new("conn-pause-toggle")
        .icon(if paused {
            AssetIcon::Play
        } else {
            AssetIcon::Pause
        })
        .text_label(if paused {
            tr::resume_refresh()
        } else {
            tr::pause_refresh()
        })
        .when(paused, |b| b.primary())
        .on_click(cx.listener(|this, _, _, cx| {
            this.toggle_conn_pause();
            cx.notify();
        }));
    let logs = Button::new("conn-logs-toggle")
        .icon(if app.conn_logs {
            IconName::ArrowLeft
        } else {
            IconName::FileText
        })
        .text_label(if app.conn_logs {
            tr::back()
        } else {
            tr::logs()
        })
        .on_click(cx.listener(|this, _, _, cx| {
            this.conn_logs = !this.conn_logs;
            cx.notify();
        }));
    let state_options: Vec<(ConnStateFilter, &'static str)> = ConnStateFilter::ALL
        .into_iter()
        .map(|f| (f, f.label()))
        .collect();
    let states = segmented::segmented(
        "conn-state",
        &state_options,
        app.conn_state_filter,
        |this, f, _, cx| {
            this.conn_state_filter = f;
            let ids = super::batch_bar::visible_ids(this, cx);
            this.conn_batch.retain_visible(&ids);
            this.sync_conn_hold();
        },
        cx,
    );

    let title = h_flex()
        .min_w_0()
        .items_center()
        .gap_2()
        .child(
            div()
                .text_size(SECTION_TITLE)
                .font_semibold()
                .text_color(theme.foreground)
                .child(tr::session(snap.total_connections)),
        )
        .child(hint(
            tr::totals(
                snap.active_connections,
                snap.closed_connections,
                snap.blocked_connections,
                snap.error_connections,
            ),
            cx,
        ));
    let actions = h_flex()
        .items_center()
        .gap_1p5()
        .when(paused, |r| {
            r.child(
                div()
                    .px_2()
                    .py_0p5()
                    .rounded(px(4.))
                    .bg(palette::status_tint(theme.warning, theme.is_dark()))
                    .text_size(BADGE_TEXT)
                    .font_medium()
                    .text_color(theme.warning)
                    .child(tr::paused_badge()),
            )
        })
        .child(pause)
        .child(logs);

    card(cx)
        .flex_shrink_0()
        .gap_2()
        .child(
            h_flex()
                .w_full()
                .items_center()
                .justify_between()
                .flex_wrap()
                .gap_2()
                .child(title)
                .child(actions),
        )
        .child(
            h_flex()
                .w_full()
                .flex_wrap()
                .items_center()
                .gap_2()
                .child(v_flex().flex_1().min_w(px(220.)).child(search_input(
                    &app.conn_search.entity(),
                    tr::search_placeholder(),
                )))
                .child(states)
                .child(protocols(app, cx)),
        )
        .when(!direct_details, |panel| {
            panel.child(hint(tr::private_direct(), cx))
        })
}

fn protocols(app: &ProxyFilterApp, cx: &Context<ProxyFilterApp>) -> Div {
    // Mixed never classifies QUIC. Only offer it for an explicit source label,
    // never by port. A previously selected filter can always be cleared.
    let quic = app.proto_filter == ProtoFilter::Quic
        || shown_snapshot(app)
            .recent_connections
            .iter()
            .any(|row| row.protocol == TransportProtocol::Quic);
    let mut options = vec![
        (ProtoFilter::All, common::all()),
        (ProtoFilter::Tcp, common::transport(TransportProtocol::Tcp)),
        (ProtoFilter::Udp, common::transport(TransportProtocol::Udp)),
    ];
    if quic {
        options.push((
            ProtoFilter::Quic,
            common::transport(TransportProtocol::Quic),
        ));
    }
    segmented::segmented(
        "conn-proto-filter",
        &options,
        app.proto_filter,
        |this, filter, _, cx| {
            this.proto_filter = filter;
            let ids = super::batch_bar::visible_ids(this, cx);
            this.conn_batch.retain_visible(&ids);
            this.sync_conn_hold();
        },
        cx,
    )
}
