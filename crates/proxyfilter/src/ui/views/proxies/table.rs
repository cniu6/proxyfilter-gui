//! The proxies table on `widgets::dense_table`: groups and nodes in one
//! virtual list with the same row height as the rules and connections tables.
//! Selection is keyed by stable ids and survives filtering; the leading
//! checkbox, drag-to-group and refresh actions have toolbar equivalents.
//! Rows reorder by dragging the leading grip or with Ctrl+Up/Down.
use super::rows::{self, Health, Kind, ProxyRow, TypeTone};
use super::{batch, tr};
use crate::core::ip_info::Place;
use crate::format::format_bytes;
use crate::i18n::{common, connections as conn_tr};
use crate::ui::chain_draft::ChainDraft;
use crate::ui::controls::deletion_icon;
use crate::ui::node_draft::{GroupDraft, NodeDraft};
use crate::ui::search::Terms;
use crate::ui::views::ip_places::{self, TipRow};
use crate::ui::widgets::columns::{self, Column, Head, Natural, Shown, Table};
use crate::ui::widgets::control::{self, ControlExt};
use crate::ui::widgets::dashed_group::{self, Edge};
use crate::ui::widgets::dense_table::{self as dt, Col};
use crate::ui::widgets::hold::pointer_watch;
use crate::ui::widgets::measure;
use crate::ui::widgets::pill::semantic_badge;
use crate::ui::widgets::reorder;
use crate::ui::widgets::upstream_picker::{self, collect_rows, Panel};
use crate::ui::{palette, tokens, Confirm, ProxyFilterApp, ProxyKindFilter};
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::{
    button::Button, h_flex, theme::ActiveTheme, tooltip::Tooltip, Disableable, Icon, IconName,
    Sizable, StyledExt,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfilter_core::ProxyGroup;
use std::borrow::Cow;
use std::collections::HashMap;
use std::net::IpAddr;
use std::rc::Rc;

#[derive(Clone, Copy)]
enum Field {
    Check,
    Name,
    Type,
    Target,
    Server,
    Exit,
    Status,
    Traffic,
    Actions,
}

/// The table's name in the preferences file.
pub(super) const KEY: &str = "proxies";

const fn column(key: &'static str, col: Col, drop: u8) -> Column {
    Column { key, col, drop }
}

const COLUMNS: [(Field, Column); 9] = [
    (Field::Check, column("check", Col::fixed(46.), 0)),
    (Field::Name, column("name", Col::grow_by(105., 1.5), 0)),
    // Room for the longest type badge.
    (Field::Type, column("kind", Col::fixed(124.), 4)),
    // The port stays whole however short the host gets.
    (Field::Target, column("target", Col::grow_by(111., 1.4), 2)),
    // Wide enough for a flag and "country province city carrier", with every
    // column still there at the default window size.
    (Field::Server, column("server", Col::grow(133.), 3)),
    (Field::Exit, column("exit", Col::grow(133.), 5)),
    // Wide enough for TCP status plus a compact UDP probe pill, and able to
    // grow when spare room is available.
    (Field::Status, column("status", Col::grow_by(168., 0.8), 1)),
    (Field::Traffic, column("traffic", Col::fixed(92.).end(), 6)),
    (Field::Actions, column("actions", Col::fixed(126.).end(), 0)),
];

fn room(app: &ProxyFilterApp) -> f32 {
    f32::from(app.content_w - dashed_group::table_inset() * 2.) - columns::FRAME
}

/// The columns there is room for, sized to what `natural` says they show and
/// to the widths the user dragged.
fn columns(app: &ProxyFilterApp, natural: &Natural) -> Vec<(Field, Shown)> {
    columns::fit(
        KEY,
        &COLUMNS.map(|(_, c)| c),
        &app.desk.tables,
        room(app),
        natural,
    )
    .into_iter()
    .filter_map(|shown| {
        let (field, _) = COLUMNS.iter().find(|(_, c)| c.key == shown.key)?;
        Some((*field, shown))
    })
    .collect()
}

fn title(field: Field) -> &'static str {
    match field {
        Field::Name => tr::col_name(),
        Field::Type => tr::col_type(),
        Field::Target => conn_tr::target(),
        Field::Server => tr::col_server(),
        Field::Exit => tr::col_exit(),
        Field::Status => conn_tr::col_state(),
        Field::Traffic => tr::col_traffic(),
        Field::Check | Field::Actions => "",
    }
}

/// What the columns need to show `rows` whole.
fn natural(rows: &[ProxyRow], cx: &App) -> Natural {
    let mut natural = Natural::new();
    let titles = COLUMNS.iter().map(|(field, c)| (c.key, title(*field)));
    columns::titles(&mut natural, cx, titles);
    // The indent, icon and the badges that follow the name.
    columns::content(
        &mut natural,
        cx,
        "name",
        rows.iter().map(|r| {
            let mut text = r.name.clone();
            let after = r.tags.iter().chain(&r.group_badges).take(3);
            for part in std::iter::once(&r.detail).chain(after) {
                text.push_str("   ");
                text.push_str(part);
            }
            Cow::Owned(text)
        }),
        40.,
    );
    columns::content(
        &mut natural,
        cx,
        "kind",
        rows.iter().map(|r| Cow::Borrowed(r.type_label.as_str())),
        14.,
    );
    columns::content(
        &mut natural,
        cx,
        "target",
        rows.iter().map(|r| Cow::Borrowed(r.target.as_str())),
        24.,
    );
    for (key, exits) in [("server", false), ("exit", true)] {
        columns::content(
            &mut natural,
            cx,
            key,
            rows.iter().map(|r| Cow::Owned(addresses(r, exits))),
            0.,
        );
        columns::content(
            &mut natural,
            cx,
            key,
            rows.iter()
                .filter_map(|r| shown_place(r, exits))
                .map(|place| Cow::Owned(ip_places::text(place))),
            ip_places::FLAG_ROOM,
        );
    }
    for row in rows {
        let status_px = measure::text(cx, &row.status, tokens::TABLE_TEXT);
        let udp_label_px = row
            .udp_probe
            .map(|udp| measure::text(cx, &rows::describe_udp_probe(udp).0, tokens::BADGE_TEXT));
        columns::at_least(
            &mut natural,
            "status",
            status_cell_width(status_px, udp_label_px),
        );
    }
    natural
}

/// Natural width for the status cell: dot, gap, status text, optional UDP pill,
/// and horizontal cell padding with a small slack for medium-weight glyphs.
fn status_cell_width(status_px: f32, udp_label_px: Option<f32>) -> f32 {
    let dot_and_gap = 7. + 6.;
    let udp_px = udp_label_px.map_or(0., |w| 6. + w + 16.);
    dot_and_gap + status_px + udp_px + 24. + 2.
}

/// Keep what the search box finds. A group stays with the members that match,
/// and all its members stay when the group itself does.
fn searched(rows: Vec<ProxyRow>, terms: &Terms, groups: &[ProxyGroup]) -> Vec<ProxyRow> {
    if terms.is_empty() {
        return rows;
    }
    let hit: std::collections::HashSet<String> = rows
        .iter()
        .filter(|row| {
            let mut texts = vec![row.name.as_str(), &row.target, &row.type_label];
            texts.extend(row.tags.iter().map(String::as_str));
            terms.hit(&texts)
        })
        .map(|row| row.id.clone())
        .collect();
    let mut keep = hit.clone();
    for group in groups {
        if hit.contains(&group.id) {
            keep.extend(group.members.iter().cloned());
        } else if group.members.iter().any(|id| hit.contains(id)) {
            keep.insert(group.id.clone());
        }
    }
    rows.into_iter()
        .filter(|row| keep.contains(&row.id))
        .collect()
}

/// Rows for the current filter, rebuilt from the live config each frame.
pub(super) fn visible(app: &ProxyFilterApp) -> Vec<ProxyRow> {
    let cfg = app.core.config.read();
    let nics: HashMap<String, String> = app
        .interfaces
        .as_deref()
        .map(|list| {
            list.iter()
                .map(|n| {
                    let label = if n.friendly_name.is_empty() {
                        n.name.clone()
                    } else {
                        n.friendly_name.clone()
                    };
                    (n.id.clone(), label)
                })
                .collect()
        })
        .unwrap_or_default();
    let ips = |id: &str| {
        let info = app.core.node_ips(id);
        (info.v4, info.v6, info.running, info.failed)
    };
    let server_ips = |id: &str| app.core.node_server_ips(id);
    let bytes = app
        .proxies_frozen_bytes
        .as_ref()
        .unwrap_or(&app.snapshot.per_proxy_bytes);
    let rows = rows::build_all(
        &cfg.proxies,
        &cfg.proxy_groups,
        &cfg.proxy_chains,
        app.proxy_filter,
        &nics,
        bytes,
        rows::Lookups {
            probe: |id: &str| app.core.probe_status(id),
            ips,
            server_ips,
        },
    );
    let mut rows = searched(rows, &Terms::new(&app.proxy_terms), &cfg.proxy_groups);
    drop(cfg);
    for row in &mut rows {
        if row.kind == Kind::Node {
            row.udp_probe = app.core.udp_probe_state(&row.id);
        }
        row.places = [
            row.server_v4.map(IpAddr::V4),
            row.server_v6.map(IpAddr::V6),
            row.v4.map(IpAddr::V4),
            row.v6.map(IpAddr::V6),
        ]
        .into_iter()
        .flatten()
        .map(|ip| (ip, app.core.ip_place(ip)))
        .collect();
    }
    rows
}

/// Scroll the table to `id`; a node listed in several groups shows the first.
pub(super) fn reveal(app: &ProxyFilterApp, id: &str) {
    let rows = visible(app);
    let found = build_entries(app, &rows)
        .iter()
        .position(|entry| matches!(entry, TableEntry::Row { row, .. } if row.id == id));
    if let Some(index) = found {
        app.proxy_scroll
            .scroll_to_item(index, gpui_kit::ScrollStrategy::Center);
    }
}

/// Payload for dragging a row. Dropped on a row of the same kind it reorders
/// that list (the selected block moves together); dropped on a group of
/// another kind it joins the group. Both have keyboard or toolbar
/// equivalents: Ctrl+Up/Down on a focused row and the group picker.
#[derive(Clone)]
struct DragProxy {
    revision: u64,
    kind: Kind,
    member_of: Option<String>,
    index: usize,
    id: String,
    name: String,
    /// Whether the grabbed entry is part of the selection, which moves with it.
    picked: bool,
}

#[derive(Clone)]
enum TableEntry {
    SectionHeader {
        title: String,
        icon: AssetIcon,
        count: usize,
    },
    Row {
        row: Box<ProxyRow>,
        edge: Edge,
        member_of: Option<String>,
        accent_group: bool,
    },
}

fn visual_ids(app: &ProxyFilterApp, rows: &[ProxyRow]) -> Vec<String> {
    let mut seen = std::collections::HashSet::with_capacity(rows.len());
    let mut ids = Vec::with_capacity(rows.len());
    for entry in build_entries(app, rows) {
        if let TableEntry::Row { row, .. } = entry {
            if seen.insert(row.id.clone()) {
                ids.push(row.id);
            }
        }
    }
    ids
}

/// Shape flat proxy rows into dashed visual boxes in `All` mode (each
/// `ProxyGroup` wraps its own members; chains and ungrouped nodes each get a
/// box). Filtered views stay flat so global list reordering remains direct.
fn build_entries(app: &ProxyFilterApp, rows: &[ProxyRow]) -> Vec<TableEntry> {
    if app.proxy_filter != ProxyKindFilter::All {
        return rows
            .iter()
            .cloned()
            .map(|row| TableEntry::Row {
                row: Box::new(row),
                edge: Edge::None,
                member_of: None,
                accent_group: false,
            })
            .collect();
    }
    let cfg = app.core.config.read();
    let by_id: HashMap<&str, &ProxyRow> = rows.iter().map(|r| (r.id.as_str(), r)).collect();
    let mut grouped_ids = std::collections::HashSet::new();
    let mut out = Vec::with_capacity(rows.len() + cfg.proxy_groups.len() + 2);
    for group in &cfg.proxy_groups {
        let Some(&g_row) = by_id.get(group.id.as_str()) else {
            continue;
        };
        let members: Vec<ProxyRow> = group
            .members
            .iter()
            .filter_map(|mid| {
                grouped_ids.insert(mid.as_str());
                by_id.get(mid.as_str()).map(|r| (*r).clone())
            })
            .collect();
        let g_edge = if members.is_empty() {
            Edge::Only
        } else {
            Edge::First
        };
        out.push(TableEntry::Row {
            row: Box::new(g_row.clone()),
            edge: g_edge,
            member_of: None,
            accent_group: true,
        });
        let m_len = members.len();
        for (i, member) in members.into_iter().enumerate() {
            let edge = if i + 1 == m_len {
                Edge::Last
            } else {
                Edge::Middle
            };
            out.push(TableEntry::Row {
                row: Box::new(member),
                edge,
                member_of: Some(group.id.clone()),
                accent_group: true,
            });
        }
    }
    let chains: Vec<ProxyRow> = rows
        .iter()
        .filter(|r| r.kind == Kind::Chain)
        .cloned()
        .collect();
    if !chains.is_empty() {
        out.push(TableEntry::SectionHeader {
            title: crate::i18n::chains::filter_chains().to_owned(),
            icon: AssetIcon::Link,
            count: chains.len(),
        });
        let c_len = chains.len();
        for (i, chain) in chains.into_iter().enumerate() {
            let edge = if i + 1 == c_len {
                Edge::Last
            } else {
                Edge::Middle
            };
            out.push(TableEntry::Row {
                row: Box::new(chain),
                edge,
                member_of: None,
                accent_group: false,
            });
        }
    }
    let ungrouped: Vec<ProxyRow> = rows
        .iter()
        .filter(|r| r.kind == Kind::Node && !grouped_ids.contains(r.id.as_str()))
        .cloned()
        .collect();
    if !ungrouped.is_empty() {
        out.push(TableEntry::SectionHeader {
            title: tr::ungrouped_nodes().to_owned(),
            icon: AssetIcon::Server,
            count: ungrouped.len(),
        });
        let u_len = ungrouped.len();
        for (i, node) in ungrouped.into_iter().enumerate() {
            let edge = if i + 1 == u_len {
                Edge::Last
            } else {
                Edge::Middle
            };
            out.push(TableEntry::Row {
                row: Box::new(node),
                edge,
                member_of: None,
                accent_group: false,
            });
        }
    }
    out
}

struct DraggedProxy(Vec<String>);

impl Render for DraggedProxy {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // 外框与所有拖动排序的预览一致（握把 + 名称）。
        reorder::preview_names(&self.0, cx)
    }
}

/// The names a drag of `grabbed` carries: the whole selection, in list order,
/// when the grabbed entry is part of it.
fn carried(app: &ProxyFilterApp, grabbed: &DragProxy) -> Vec<String> {
    if !app.node_batch.is_selected(&grabbed.id) {
        return vec![grabbed.name.clone()];
    }
    let cfg = app.core.config.read();
    let picked = |id: &str| app.node_batch.is_selected(id);
    let nodes = cfg
        .proxies
        .iter()
        .filter(|n| picked(&n.id))
        .map(|n| &n.name);
    let groups = cfg
        .proxy_groups
        .iter()
        .filter(|g| picked(&g.id))
        .map(|g| &g.name);
    let chains = cfg
        .proxy_chains
        .iter()
        .filter(|c| picked(&c.id))
        .map(|c| &c.name);
    nodes.chain(groups).chain(chains).cloned().collect()
}

/// The refresh button in the two address headings: it asks for the ticked
/// rows, or for every listed one. Exit addresses come from a third party, and
/// the button says so.
fn refresh_all(
    app: &ProxyFilterApp,
    field: Field,
    rows: &[ProxyRow],
    cx: &Context<ProxyFilterApp>,
) -> Option<AnyElement> {
    if !matches!(field, Field::Server | Field::Exit) {
        return None;
    }
    let exits = matches!(field, Field::Exit);
    let tooltip = if exits {
        format!(
            "{}\n{}",
            tr::refresh_visible_exits(),
            tr::exit_third_party_notice()
        )
    } else {
        tr::refresh_servers().to_owned()
    };
    let revision = app.core.config_revision();
    Some(control::refresh_button(
        ("address-refresh-spin", usize::from(exits)),
        dt::icon_action(
            ("address-refresh", usize::from(exits)),
            AssetIcon::RefreshCw,
            tooltip,
        )
        .disabled(rows.is_empty()),
        cx.listener(move |this, _, _, cx| {
            if this.core.config_revision() != revision
                || this.active_tab != crate::ui::NavTab::Proxies
            {
                return;
            }
            let ids = if this.node_batch.is_empty() {
                this.visible_ids()
            } else {
                this.node_batch.selected_ids()
            };
            if exits {
                this.refresh_exits_for(&ids, cx);
            } else {
                this.refresh_servers_for(&ids, cx);
            }
        }),
        AssetIcon::RefreshCw,
        if exits {
            rows.iter().any(|row| row.ip_running)
        } else {
            app.core.any_probe_running()
        },
        cx,
    ))
}

pub(super) fn render(
    app: &ProxyFilterApp,
    rows: Vec<ProxyRow>,
    cx: &Context<ProxyFilterApp>,
) -> Div {
    let natural = natural(&rows, cx);
    let cols = columns(app, &natural);
    let heads = cols
        .iter()
        .map(|(field, _)| Head {
            tool: refresh_all(app, *field, &rows, cx),
            ..Head::new(title(*field))
        })
        .collect();
    let shown: Vec<Shown> = cols.iter().map(|(_, shown)| *shown).collect();
    let all = COLUMNS.map(|(field, c)| (c, title(field).into())).into();
    let layout = Table::new(KEY, all, &app.desk.tables);
    let frame = dt::frame(cx).min_h(px(132.)).when(!app.tables_fill(), |t| {
        t.flex_none().h(crate::ui::tokens::SCROLLED_TABLE_H)
    });
    let header = div().px(dashed_group::table_inset()).child(columns::band(
        &layout,
        &shown,
        heads,
        tokens::TABLE_HEADER_H,
        &natural,
        app,
        cx,
    ));
    let inset = f32::from(dashed_group::table_inset()) * 2.;
    let sizes = (
        columns::span(&shown) + columns::FRAME + inset,
        room(app) + columns::FRAME + inset,
    );
    let across = app.desk.across(KEY);
    let weak = cx.weak_entity();
    let watch = pointer_watch(app.proxies_hovered, move |inside, cx| {
        let _ = weak.update(cx, |this, cx| {
            this.hover_proxies(inside);
            cx.notify();
        });
    });
    if rows.is_empty() {
        let (title, detail) = if !app.proxy_terms.is_empty() {
            (
                crate::i18n::desk::no_match(),
                crate::i18n::desk::no_match_hint(),
            )
        } else if app.core.config.read().proxies.is_empty()
            && app.core.config.read().proxy_groups.is_empty()
            && app.core.config.read().proxy_chains.is_empty()
        {
            (tr::empty_title(), tr::no_nodes())
        } else if app.proxy_filter == crate::ui::ProxyKindFilter::Chains {
            (tr::empty_title(), crate::i18n::chains::rows_empty())
        } else {
            (tr::empty_title(), tr::no_groups_or_nodes())
        };
        return frame
            .child(dt::sideways(
                "proxies-across",
                sizes,
                &across,
                None,
                tokens::TABLE_HEADER_H,
                header,
                dt::empty(title, detail, None, cx),
            ))
            .child(watch);
    }
    let (groups, chains, nodes) = rows.iter().fold((0, 0, 0), |(g, c, n), r| match r.kind {
        Kind::Group => (g + 1, c, n),
        Kind::Chain => (g, c + 1, n),
        Kind::Node => (g, c, n + 1),
    });
    let node_rows = || rows.iter().filter(|r| r.kind == Kind::Node);
    let online = node_rows()
        .filter(|r| matches!(r.health, Health::Up(_)))
        .count();
    let total = format_bytes(node_rows().map(|r| r.bytes).sum());
    let entries = std::rc::Rc::new(build_entries(app, &rows));
    let show_group_badges = app.proxy_filter != ProxyKindFilter::All;
    let cols = std::rc::Rc::new(cols);
    let body = dt::rows(
        "proxy-rows",
        entries.len(),
        &app.proxy_scroll,
        cx,
        move |this, range, _, cx| {
            let theme = cx.theme();
            range
                .filter_map(|ix| entries.get(ix).map(|entry| (ix, entry)))
                .map(|(ix, entry)| match entry {
                    TableEntry::SectionHeader { title, icon, count } => {
                        let accent = theme.muted_foreground;
                        let hdr = dashed_group::header_row(
                            SharedString::from(format!("proxy-section-{ix}-{title}")),
                            *icon,
                            title.clone(),
                            *count,
                            accent,
                            None,
                            cx,
                        );
                        dashed_group::wrap(Edge::First, accent, hdr).into_any_element()
                    }
                    TableEntry::Row {
                        row,
                        edge,
                        member_of,
                        accent_group,
                    } => {
                        let accent = if *accent_group {
                            theme.primary
                        } else {
                            theme.muted_foreground
                        };
                        let inner = row_el(
                            this,
                            row,
                            ix,
                            member_of.as_deref(),
                            &cols,
                            show_group_badges,
                            cx,
                        );
                        let heads_box = *accent_group && row.kind == Kind::Group;
                        let inner = div()
                            .size_full()
                            .when(heads_box, |d| d.bg(dashed_group::header_tint(accent, cx)))
                            .child(inner);
                        dashed_group::wrap(*edge, accent, inner).into_any_element()
                    }
                })
                .collect()
        },
    );
    frame
        .child(dt::sideways(
            "proxies-across",
            sizes,
            &across,
            Some(&app.proxy_scroll),
            tokens::TABLE_HEADER_H,
            header,
            body,
        ))
        .child(dashed_group::align_footer(dt::footer(
            if chains == 0 {
                tr::table_summary(groups, nodes, online, total)
            } else {
                crate::i18n::chains::table_summary(groups, chains, nodes, online, total)
            },
            tr::table_hint(),
            cx,
        )))
        .child(watch)
}

fn row_el(
    app: &ProxyFilterApp,
    row: &ProxyRow,
    index: usize,
    member_of: Option<&str>,
    cols: &[(Field, Shown)],
    show_group_badges: bool,
    cx: &Context<ProxyFilterApp>,
) -> Stateful<Div> {
    let theme = cx.theme().clone();
    let id = row.id.clone();
    let dblclick_id = id.clone();
    let kind = row.kind;
    let stale = app.node_batch.revision_mismatch(app.core.config_revision());
    let selected = !stale && app.node_batch.is_selected(&row.id);
    let aria = tr::select_row_a11y(
        row.name.clone(),
        match kind {
            Kind::Group => tr::filter_groups(),
            Kind::Chain => crate::i18n::chains::filter_chains(),
            Kind::Node => tr::filter_nodes(),
        }
        .to_owned(),
        row.status.clone(),
    );
    let aria = format!(
        "{} · {} · {} · {}",
        aria,
        row.target,
        addresses(row, false),
        addresses(row, true)
    );
    let key_id = row.id.clone();
    let mut line = dt::row(
        ("proxy-row", hash(&row.id, kind, member_of)),
        selected,
        false,
        cx,
    )
    // A visit from a picker points its entry out until a row is clicked.
    .when(app.proxy_spot.as_deref() == Some(row.id.as_str()), |line| {
        line.bg(theme.primary.opacity(0.18))
            .border_1()
            .border_color(theme.primary)
    })
    .role(Role::CheckBox)
    .aria_label(aria.clone())
    .aria_toggled(Toggled::from(selected))
    .tab_index(0)
    .cursor_pointer()
    .focus_visible(|style| style.border_1().border_color(theme.primary))
    .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
        if let Some(step) = reorder::step_from(event, cx) {
            let how = match step {
                reorder::Step::Up => batch::Move::Up,
                reorder::Step::Down => batch::Move::Down,
            };
            this.run_move_for(std::slice::from_ref(&key_id), how, window, cx);
            cx.stop_propagation();
            window.prevent_default();
        }
    }))
    .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
        this.proxy_spot = None;
        let ids = if this.proxy_filter == ProxyKindFilter::All {
            visual_ids(this, &visible(this))
        } else {
            this.visible_ids()
        };
        this.node_batch.toggle(
            &id,
            event.modifiers().shift,
            &ids,
            this.core.config_revision(),
        );
        cx.notify();
    }))
    .on_mouse_down(
        MouseButton::Left,
        cx.listener(move |this, event: &MouseDownEvent, window, cx| {
            if event.click_count >= 2 {
                open_editor(this, kind, &dblclick_id, window, cx);
            }
        }),
    );
    // 每行都能拖：落在同类行上是排序（与其他列表同样的上下落点线），
    // 节点或代理链落在代理组上是加入该组（整行描边，表示“放进去”）。
    let member_of_drag = member_of.map(str::to_owned);
    let app_handle = cx.entity();
    let picked = app.node_batch.is_selected(&row.id);
    line = line.on_drag(
        DragProxy {
            revision: app.core.config_revision(),
            kind,
            member_of: member_of_drag.clone(),
            index,
            id: row.id.clone(),
            name: row.name.clone(),
            picked,
        },
        move |drag, _, _, cx| {
            let names = carried(app_handle.read(cx), drag);
            cx.new(|_| DraggedProxy(names))
        },
    );
    if kind == Kind::Group {
        let label = tr::group_drop_a11y(row.name.clone());
        line = line.aria_label(format!("{aria} · {label}"));
    }
    let target = row.id.clone();
    let target_over = target.clone();
    let target_group = member_of.map(str::to_owned);
    let target_group_over = target_group.clone();
    // Whether dropping `dragged` here changes the order, not a group.
    let reorders = move |dragged: &DragProxy| {
        if target_group_over.is_some() {
            dragged.member_of.as_deref() == target_group_over.as_deref()
        } else {
            dragged.member_of.is_none() && dragged.kind == kind
        }
    };
    let into_group = kind == Kind::Group || target_group.is_some();
    let drop = std::rc::Rc::new(
        move |this: &mut ProxyFilterApp,
              dragged: &DragProxy,
              top: bool,
              window: &mut Window,
              cx: &mut Context<ProxyFilterApp>| {
            if dragged.revision != this.core.config_revision()
                || this.active_tab != crate::ui::NavTab::Proxies
                || dragged.id == target
            {
                return;
            }
            if let Some(gid) = target_group.as_deref() {
                if dragged.member_of.as_deref() == Some(gid) {
                    this.run_reorder_member(gid, &dragged.id, &target, top, window, cx);
                } else {
                    this.node_batch.sync_revision(this.core.config_revision());
                    let ids = if this.node_batch.is_selected(&dragged.id) {
                        this.node_batch.selected_ids()
                    } else {
                        vec![dragged.id.clone()]
                    };
                    this.add_ids_to_group(&ids, gid, window, cx);
                }
            } else if dragged.kind == kind && dragged.member_of.is_none() {
                this.run_move_to(&dragged.id, &target, top, window, cx);
            } else if kind == Kind::Group {
                this.node_batch.sync_revision(this.core.config_revision());
                let ids = if this.node_batch.is_selected(&dragged.id) {
                    this.node_batch.selected_ids()
                } else {
                    vec![dragged.id.clone()]
                };
                this.add_ids_to_group(&ids, &target, window, cx);
            }
        },
    );
    let drop_top = drop.clone();
    let over_id = target_over.clone();
    let over = reorders.clone();
    line = line
        .drag_over::<DragProxy>(move |style, dragged, _, cx| {
            if dragged.id == over_id {
                return style;
            }
            if over(dragged) {
                // Dropping a selection onto one of its own rows moves nothing.
                if dragged.picked && picked {
                    style
                } else {
                    reorder::drop_style(style, dragged.index, index, cx)
                }
            } else if into_group {
                style
                    .border_2()
                    .border_color(cx.theme().primary)
                    .bg(cx.theme().primary.opacity(0.10))
            } else {
                style
            }
        })
        .on_drop::<DragProxy>(cx.listener(move |this, dragged: &DragProxy, window, cx| {
            drop(this, dragged, false, window, cx);
        }));
    line = reorder::drop_zones::<DragProxy>(
        line,
        index == 0,
        move |dragged| {
            let lands =
                dragged.id != target_over && reorders(dragged) && !(dragged.picked && picked);
            lands.then_some(reorder::Line::Below)
        },
        cx.listener(move |this, dragged: &DragProxy, window, cx| {
            drop_top(this, dragged, true, window, cx);
        }),
    );
    let is_member = member_of.is_some();
    for &(field, shown) in cols {
        let mut slot = dt::cell(shown.col);
        // A flag and its place need more of the column than plain text does.
        if matches!(field, Field::Server | Field::Exit) {
            slot = slot.px(px(4.));
        }
        line = line.child(slot.child(cell(
            app,
            row,
            field,
            member_of,
            is_member,
            show_group_badges,
            cx,
        )));
    }
    line
}

fn hash(id: &str, kind: Kind, member_of: Option<&str>) -> usize {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (id, kind as u8, member_of).hash(&mut h);
    h.finish() as usize
}

pub(super) fn open_editor(
    this: &mut ProxyFilterApp,
    kind: Kind,
    id: &str,
    window: &mut Window,
    cx: &mut Context<ProxyFilterApp>,
) {
    let cfg = this.core.config.read().clone();
    this.proxies_hovered = false;
    this.proxies_frozen_bytes = None;
    this.interfaces = None;
    this.confirm = None;
    match kind {
        Kind::Group => {
            let group = cfg.proxy_groups.into_iter().find(|g| g.id == id);
            this.group = Some(GroupDraft::new(group, window, cx));
        }
        Kind::Chain => {
            let chain = cfg.proxy_chains.into_iter().find(|c| c.id == id);
            this.chain = Some(ChainDraft::new(chain, window, cx));
        }
        Kind::Node => {
            let node = cfg.proxies.into_iter().find(|n| n.id == id);
            this.node = Some(NodeDraft::new(node, window, cx));
        }
    }
    cx.notify();
}

fn cell(
    app: &ProxyFilterApp,
    row: &ProxyRow,
    field: Field,
    member_of: Option<&str>,
    is_member: bool,
    show_group_badges: bool,
    cx: &Context<ProxyFilterApp>,
) -> AnyElement {
    let theme = cx.theme();
    match field {
        Field::Check => h_flex()
            .items_center()
            .gap_2()
            .child(reorder::grip(cx))
            .child(checkbox(app, row, cx))
            .into_any_element(),
        Field::Name => {
            let (icon, tint) = match row.kind {
                Kind::Group => (AssetIcon::Layers, theme.primary),
                Kind::Chain => (AssetIcon::Link, theme.primary),
                Kind::Node => (AssetIcon::Server, theme.muted_foreground),
            };
            let shown_groups = if show_group_badges {
                row.group_badges.as_slice()
            } else {
                &[]
            };
            let shown_tags = &row.tags[..row.tags.len().min(2)];
            let extra_tags = row.tags.len().saturating_sub(2);
            // A narrow column cuts the note, the badges or a long name off.
            let full = [row.name.as_str(), row.detail.as_str()]
                .into_iter()
                .chain(row.tags.iter().map(String::as_str))
                .filter(|part| !part.is_empty())
                .collect::<Vec<_>>()
                .join(" · ");
            let cut =
                !row.detail.is_empty() || !row.tags.is_empty() || row.name.chars().count() > 12;
            h_flex()
                .id(SharedString::from(format!(
                    "proxy-name-{}-{}",
                    member_of.unwrap_or(""),
                    row.id
                )))
                .when(cut, |name| {
                    name.tooltip(move |window, cx| Tooltip::new(full.clone()).build(window, cx))
                })
                .min_w_0()
                .w_full()
                .items_center()
                .gap_1p5()
                .when(is_member, |c| c.pl_3())
                .child(
                    Icon::new(icon)
                        .with_size(px(14.))
                        .text_color(tint)
                        .flex_shrink_0(),
                )
                .child(
                    div()
                        .min_w_0()
                        .max_w_full()
                        .truncate()
                        .when(row.kind == Kind::Group, |d| d.font_medium())
                        .child(row.name.clone()),
                )
                // Takes only what the name leaves. A badge that does not fit
                // wraps to a second line that is never shown, so none is cut
                // in half; the empty first item lets even the first one wrap.
                .child(
                    h_flex()
                        .flex_1()
                        .min_w_0()
                        .h(px(19.))
                        .flex_wrap()
                        .overflow_hidden()
                        .items_center()
                        .gap_x_1p5()
                        .child(div().w_0().h(px(19.)))
                        // Under its own box the group shows the same count
                        // pill as the other headings; the latency bounds stay
                        // in the tooltip.
                        .when_some(row.members.filter(|_| !show_group_badges), |c, count| {
                            c.child(dashed_group::count_pill(count, cx))
                        })
                        .when(
                            !row.detail.is_empty() && (show_group_badges || row.members.is_none()),
                            |c| c.child(dt::muted(row.detail.clone(), cx).min_w_0().truncate()),
                        )
                        .children(
                            shown_groups
                                .iter()
                                .take(2)
                                .map(|g| semantic_badge(g.clone(), theme.muted_foreground, cx)),
                        )
                        .children(
                            shown_tags
                                .iter()
                                .map(|t| semantic_badge(t.clone(), theme.link, cx)),
                        )
                        .when(extra_tags > 0, |c| {
                            c.child(semantic_badge(
                                format!("+{extra_tags}"),
                                theme.muted_foreground,
                                cx,
                            ))
                        })
                        .when(row.has_auth, |c| {
                            c.child(semantic_badge(
                                crate::i18n::upstream_auth::auth_badge(),
                                theme.warning,
                                cx,
                            ))
                        })
                        .when(row.insecure_tls, |c| {
                            c.child(semantic_badge(
                                crate::i18n::upstream_auth::insecure_tls_badge(),
                                theme.danger,
                                cx,
                            ))
                        })
                        .when(row.tls_fragment, |c| {
                            c.child(semantic_badge(
                                crate::i18n::upstream_auth::tls_fragment_badge(),
                                theme.link,
                                cx,
                            ))
                        })
                        .when_some(row.nic.clone(), |c, nic| {
                            c.child(semantic_badge(nic, theme.link, cx))
                        }),
                )
                .into_any_element()
        }
        Field::Type => {
            let color = match row.tone {
                TypeTone::Strategy => theme.primary,
                TypeTone::Socks => palette::metric_colors(cx).down,
                TypeTone::Http => palette::metric_colors(cx).up,
                TypeTone::Shadowsocks => theme.chart_2,
            };
            semantic_badge(row.type_label.clone(), color, cx)
                .max_w_full()
                .into_any_element()
        }
        Field::Target if !row.choices.is_empty() => reorder::shield(
            div()
                .min_w_0()
                .child(member_picker(app, row, member_of, cx)),
        )
        .into_any_element(),
        Field::Target if row.kind == Kind::Node => {
            // The host is often cut off; the panel has it whole, to copy.
            let listed = vec![TipRow {
                family: "",
                address: row.target.clone(),
                place: None,
            }];
            crate::ui::views::connections::table::endpoint_cell(&row.target)
                .id(SharedString::from(format!(
                    "proxy-endpoint-{}-{}",
                    member_of.unwrap_or(""),
                    row.id
                )))
                .hoverable_tooltip(move |window, cx| {
                    ip_places::tip(title(Field::Target).into(), listed.clone(), window, cx)
                })
                .text_color(theme.muted_foreground)
                .into_any_element()
        }
        Field::Target => {
            let full = row.target.clone();
            div()
                .id(SharedString::from(format!("proxy-target-{}", row.id)))
                .tooltip(move |window, cx| Tooltip::new(full.clone()).build(window, cx))
                .min_w_0()
                .truncate()
                .when(row.kind != Kind::Group, |d| {
                    d.text_ellipsis_middle().text_color(theme.muted_foreground)
                })
                .child(row.target.clone())
                .into_any_element()
        }
        Field::Server => address_cell(row, false, member_of, cx).into_any_element(),
        Field::Exit => address_cell(row, true, member_of, cx).into_any_element(),
        Field::Status => status(row, member_of, cx).into_any_element(),
        Field::Traffic => div()
            .when(row.bytes == 0, |d| d.text_color(theme.muted_foreground))
            .child(format_bytes(row.bytes))
            .into_any_element(),
        Field::Actions => actions(row, member_of, cx).into_any_element(),
    }
}

/// A checkbox drawn inside the leading cell. The whole row has the checkbox
/// role and aria state, so the icon stays decorative for screen readers.
fn checkbox(app: &ProxyFilterApp, row: &ProxyRow, cx: &Context<ProxyFilterApp>) -> Div {
    let theme = cx.theme();
    let stale = app.node_batch.revision_mismatch(app.core.config_revision());
    let selected = !stale && app.node_batch.is_selected(&row.id);
    div()
        .w(px(14.))
        .h(px(14.))
        .rounded(px(3.))
        .border_1()
        .border_color(if selected {
            theme.primary
        } else {
            theme.border
        })
        .flex()
        .items_center()
        .justify_center()
        .flex_shrink_0()
        .when(selected, |box_| {
            box_.bg(theme.primary).child(
                Icon::new(IconName::Check)
                    .with_size(px(10.))
                    .text_color(theme.primary_foreground),
            )
        })
}

fn addresses(row: &ProxyRow, exits: bool) -> String {
    if exits && row.ip_running {
        return tr::exit_running().to_owned();
    }
    if exits && row.ip_failed {
        return tr::exit_failed().to_owned();
    }
    let (v4, v6) = if exits {
        (row.v4, row.v6)
    } else {
        (row.server_v4, row.server_v6)
    };
    let mut parts = Vec::new();
    if let Some(ip) = v4 {
        parts.push(if exits {
            tr::exit_v4(ip)
        } else {
            tr::server_v4(ip)
        });
    }
    if let Some(ip) = v6 {
        parts.push(if exits {
            tr::exit_v6(ip)
        } else {
            tr::server_v6(ip)
        });
    }
    if parts.is_empty() {
        return if exits {
            tr::exit_unknown()
        } else {
            tr::server_unknown()
        }
        .to_owned();
    }
    parts.join(" · ")
}

/// The place of the address a cell shows, when it shows one.
fn shown_place(row: &ProxyRow, exits: bool) -> Option<&Place> {
    if exits && (row.ip_running || row.ip_failed) {
        return None;
    }
    let (v4, v6) = if exits {
        (row.v4, row.v6)
    } else {
        (row.server_v4, row.server_v6)
    };
    let shown = v4.map(IpAddr::V4).or(v6.map(IpAddr::V6))?;
    place_of(row, shown)
}

fn place_of(row: &ProxyRow, ip: IpAddr) -> Option<&Place> {
    row.places
        .iter()
        .find(|(address, _)| *address == ip)
        .map(|(_, place)| place)
}

fn address_cell(row: &ProxyRow, exits: bool, member_of: Option<&str>, cx: &App) -> Stateful<Div> {
    let full = addresses(row, exits);
    let label = if exits {
        tr::col_exit()
    } else {
        tr::col_server()
    };
    let (v4, v6) = if exits {
        (row.v4, row.v6)
    } else {
        (row.server_v4, row.server_v6)
    };
    let text = if exits && (row.ip_running || row.ip_failed) {
        full.clone()
    } else {
        match (v4, v6) {
            (Some(a), Some(_)) => format!("{a} +1"),
            (Some(a), None) => a.to_string(),
            (None, Some(a)) => a.to_string(),
            _ => full.clone(),
        }
    };
    let listed: Vec<TipRow> = [
        v4.map(|ip| ("IPv4", IpAddr::V4(ip))),
        v6.map(|ip| ("IPv6", IpAddr::V6(ip))),
    ]
    .into_iter()
    .flatten()
    .map(|(family, address)| TipRow {
        family,
        address: address.to_string(),
        place: place_of(row, address).cloned(),
    })
    .collect();
    let shown = shown_place(row, exits);
    let spoken = match shown {
        Some(place) => format!("{label} · {full} · {}", ip_places::text(place)),
        None => format!("{label} · {full}"),
    };
    let cell = div()
        .id(SharedString::from(format!(
            "proxy-address-{exits}-{}-{}",
            member_of.unwrap_or(""),
            row.id
        )))
        .role(Role::Label)
        .aria_value(tr::server_a11y(row.name.clone(), spoken.clone()))
        .min_w_0()
        .w_full()
        .when(v4.is_none() && v6.is_none(), |el| {
            el.text_color(cx.theme().muted_foreground)
        });
    let cell = match shown {
        // Two lines in one row: the address, then its flag and place.
        Some(place) => cell
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_ellipsis_middle()
                    .line_height(px(14.))
                    .child(text),
            )
            .child(ip_places::line(place, cx)),
        None => cell.truncate().text_ellipsis_middle().child(text),
    };
    if listed.is_empty() || (exits && (row.ip_running || row.ip_failed)) {
        cell.tooltip(move |window, cx| Tooltip::new(spoken.clone()).build(window, cx))
    } else {
        cell.hoverable_tooltip(move |window, cx| {
            ip_places::tip(label.into(), listed.clone(), window, cx)
        })
    }
}

fn status(row: &ProxyRow, member_of: Option<&str>, cx: &App) -> Div {
    let theme = cx.theme();
    let color = match row.health {
        Health::Up(_) => theme.success,
        Health::Down => theme.danger,
        Health::Fallback => theme.warning,
        Health::Unknown => theme.muted_foreground,
    };
    let status_text = row.status.clone();
    let scope = member_of.unwrap_or("");
    let keep_whole = matches!(row.health, Health::Up(_));
    h_flex()
        .min_w_0()
        .w_full()
        .overflow_hidden()
        .items_center()
        .gap_1p5()
        .child(div().size(px(7.)).rounded_full().bg(color).flex_shrink_0())
        .child(
            div()
                .id(SharedString::from(format!(
                    "proxy-status-{scope}-{}",
                    row.id
                )))
                .tooltip(move |window, cx| Tooltip::new(status_text.clone()).build(window, cx))
                .when(keep_whole, |d| d.flex_shrink_0())
                .when(!keep_whole, |d| d.min_w_0().truncate())
                .when(matches!(row.health, Health::Unknown), |d| {
                    d.text_color(theme.muted_foreground)
                })
                .child(row.status.clone()),
        )
        .when_some(row.udp_probe, |h, udp| {
            let (label, tip, tone) = rows::describe_udp_probe(udp);
            let pill = crate::ui::widgets::pill::tag_pill(label, tone, cx);
            h.child(match tip {
                Some(tip) => div()
                    .id(SharedString::from(format!("udp-badge-{scope}-{}", row.id)))
                    .tooltip(move |w, cx| Tooltip::new(tip).build(w, cx))
                    .flex_shrink_0()
                    .child(pill)
                    .into_any_element(),
                None => div().flex_shrink_0().child(pill).into_any_element(),
            })
        })
}

/// Manual groups: the member is chosen right in the row, from the dropdown
/// every node choice in the app uses.
fn member_picker(
    app: &ProxyFilterApp,
    row: &ProxyRow,
    member_of: Option<&str>,
    cx: &Context<ProxyFilterApp>,
) -> Div {
    let label = row
        .chosen
        .as_ref()
        .and_then(|id| row.choices.iter().find(|(m, _)| m == id))
        .map_or_else(|| row.target.clone(), |(_, l)| l.clone());
    let members: Vec<String> = row.choices.iter().map(|(id, _)| id.clone()).collect();
    let chosen = row.chosen.clone();
    let group_id = row.id.clone();
    let key = format!("proxy-member-{}-{}", member_of.unwrap_or("root"), row.id);
    let trigger = Button::new(SharedString::from(format!("{key}-trigger")))
        .dense()
        .dropdown_caret(true)
        .text_label(label)
        .tooltip(tr::set_active());
    upstream_picker::dropdown(
        app,
        key,
        trigger,
        false,
        move |app, _, _| {
            let mut rows = collect_rows(&app.core.config.read());
            rows.retain(|row| members.contains(&row.id));
            let gid = group_id.clone();
            let mut panel = Panel::new(
                rows,
                Rc::new(move |this, row, _, window, cx| {
                    this.upstream_menu = None;
                    this.select_group_member(gid.clone(), row.id.clone(), window, cx);
                    cx.notify();
                }),
            );
            panel.selected = chosen.iter().cloned().collect();
            panel
        },
        cx,
    )
}

fn actions(row: &ProxyRow, member_of: Option<&str>, cx: &Context<ProxyFilterApp>) -> Stateful<Div> {
    let key = format!(
        "{}-{}-{}",
        match row.kind {
            Kind::Group => "g",
            Kind::Chain => "c",
            Kind::Node => "n",
        },
        member_of.unwrap_or("root"),
        row.id
    );
    let probe_id = row.id.clone();
    let probe_tip = match row.kind {
        Kind::Group => tr::probe_group().to_owned(),
        Kind::Chain => crate::i18n::chains::probe().to_owned(),
        Kind::Node => format!("{} / {}", tr::probe(), tr::udp_test_action()),
    };
    let (kind, id) = (row.kind, row.id.clone());
    let name = row.name.clone();
    let refresh_id = id.clone();
    let confirm = match row.kind {
        Kind::Group => Confirm::DeleteGroup(row.id.clone()),
        Kind::Chain => Confirm::DeleteChain(row.id.clone()),
        Kind::Node => Confirm::DeleteNode(row.id.clone()),
    };
    h_flex()
        .id(format!("proxy-actions-{key}"))
        .items_center()
        .justify_end()
        .gap_0p5()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(|_, _, cx| cx.stop_propagation())
        .child(
            dt::icon_action(
                format!("probe-{key}"),
                AssetIcon::Activity,
                probe_tip.clone(),
            )
            .accessibility_label(format!("{probe_tip} · {}", row.name))
            .disabled(row.kind == Kind::Node && row.probe_ids.is_empty())
            .on_click(cx.listener(move |this, _, _, cx| {
                this.refresh_servers_for(std::slice::from_ref(&probe_id), cx);
            })),
        )
        .child(control::refresh_button(
            format!("refresh-ip-{key}-spin"),
            dt::icon_action(
                format!("refresh-ip-{key}"),
                AssetIcon::RefreshCw,
                tr::refresh_ips(),
            )
            .accessibility_label(tr::refresh_ips_a11y(name.clone()))
            .disabled(row.ip_running),
            cx.listener(move |this, _, _, cx| {
                this.refresh_exits_for(std::slice::from_ref(&refresh_id), cx);
            }),
            AssetIcon::RefreshCw,
            row.ip_running,
            cx,
        ))
        .child(
            dt::icon_action(format!("edit-{key}"), AssetIcon::SquarePen, common::edit())
                .accessibility_label(format!("{} · {}", common::edit(), row.name))
                .on_click(cx.listener(move |this, _, window, cx| {
                    open_editor(this, kind, &id, window, cx);
                })),
        )
        .child(deletion_icon(&row.name, confirm, key, cx))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::table_prefs::TablePrefs;
    use core::prelude::v1::test;

    #[test]
    fn status_column_widens_for_udp_probe_pill() {
        let without_udp = status_cell_width(48., None);
        let with_udp = status_cell_width(48., Some(112.));
        assert!(with_udp > without_udp);
        assert!(
            with_udp > 168.,
            "expected natural width > 168, got {with_udp}"
        );

        let mut natural = Natural::new();
        columns::at_least(&mut natural, "status", with_udp);
        let shown = columns::fit(
            KEY,
            &COLUMNS.map(|(_, c)| c),
            &TablePrefs::default(),
            1400.,
            &natural,
        );
        let status_col = shown.iter().find(|c| c.key == "status").unwrap();
        match status_col.col.width {
            dt::Width::Grow { min, .. } => {
                assert!(
                    min >= with_udp.ceil(),
                    "expected min >= {}, got {min}",
                    with_udp.ceil()
                );
            }
            dt::Width::Fixed(w) => panic!("expected status column to grow, got fixed {w}"),
        }
    }
}
