//! The proxies table on `widgets::dense_table`: groups and nodes in one
//! virtual list with the same row height, icons and actions as the rules and
//! connections tables. Every row has probe, pen (edit) and delete; a manual
//! group picks its member from a compact dropdown in the target column.
use super::rows::{self, Health, Kind, ProxyRow, TypeTone};
use crate::format::format_bytes;
use crate::i18n::{common, connections as conn_tr, nodes as tr};
use crate::ui::chain_draft::ChainDraft;
use crate::ui::controls::deletion_icon;
use crate::ui::node_draft::{GroupDraft, NodeDraft};
use crate::ui::widgets::control::{self, ControlExt};
use crate::ui::widgets::dense_table::{self as dt, Col};
use crate::ui::widgets::pill::semantic_badge;
use crate::ui::{palette, Confirm, ProxyFilterApp};
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::{h_flex, theme::ActiveTheme, Disableable, Icon, Sizable};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::collections::HashMap;

#[derive(Clone, Copy)]
enum Field {
    Name,
    Type,
    Target,
    Status,
    Traffic,
    Actions,
}

const WIDE: [(Field, Col); 6] = [
    (Field::Name, Col::grow_by(170., 1.5)),
    (Field::Type, Col::fixed(170.)),
    (Field::Target, Col::grow_by(150., 1.3)),
    (Field::Status, Col::fixed(128.)),
    (Field::Traffic, Col::fixed(110.).end()),
    (Field::Actions, Col::fixed(116.).end()),
];

const NARROW: [(Field, Col); 3] = [
    (Field::Name, Col::grow_by(160., 1.5)),
    (Field::Status, Col::fixed(128.)),
    (Field::Actions, Col::fixed(116.).end()),
];

fn columns(compact: bool) -> &'static [(Field, Col)] {
    if compact {
        &NARROW
    } else {
        &WIDE
    }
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
    rows::build_all(
        &cfg.proxies,
        &cfg.proxy_groups,
        &cfg.proxy_chains,
        app.proxy_filter,
        &nics,
        &app.snapshot.per_proxy_bytes,
        |id| app.core.probe_status(id),
    )
}

pub(super) fn render(app: &ProxyFilterApp, rows: &[ProxyRow], cx: &Context<ProxyFilterApp>) -> Div {
    let cols = columns(app.compact);
    let labels = cols
        .iter()
        .map(|(field, _)| {
            dt::label(match field {
                Field::Name => tr::col_name(),
                Field::Type => tr::col_type(),
                Field::Target => conn_tr::target(),
                Field::Status => conn_tr::col_state(),
                Field::Traffic => tr::col_traffic(),
                Field::Actions => "",
            })
        })
        .collect();
    let plain: Vec<Col> = cols.iter().map(|(_, c)| *c).collect();
    let frame = dt::frame(cx).child(dt::header(&plain, labels, cx));
    if rows.is_empty() {
        let (title, detail) = if app.core.config.read().proxies.is_empty()
            && app.core.config.read().proxy_groups.is_empty()
        {
            (tr::empty_title(), tr::no_nodes())
        } else if app.proxy_filter == crate::ui::ProxyKindFilter::Chains {
            (tr::empty_title(), crate::i18n::chains::rows_empty())
        } else {
            (tr::empty_title(), tr::no_groups_or_nodes())
        };
        return frame.child(dt::empty(title, detail, None, cx));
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
    frame
        .child(dt::body(
            "proxy-rows",
            rows.len(),
            &app.proxy_scroll,
            cx,
            |this, range, _, cx| {
                let rows = visible(this);
                range
                    .filter_map(|ix| rows.get(ix))
                    .map(|row| row_el(this, row, cx).into_any_element())
                    .collect()
            },
        ))
        .child(dt::footer(
            if chains == 0 {
                tr::table_summary(groups, nodes, online, total)
            } else {
                crate::i18n::chains::table_summary(groups, chains, nodes, online, total)
            },
            tr::table_hint(),
            cx,
        ))
}

fn row_el(app: &ProxyFilterApp, row: &ProxyRow, cx: &Context<ProxyFilterApp>) -> Stateful<Div> {
    let id = row.id.clone();
    let kind = row.kind;
    let mut line = dt::row(("proxy-row", hash(&row.id, kind)), false, false, cx).on_mouse_down(
        MouseButton::Left,
        cx.listener(move |this, event: &MouseDownEvent, window, cx| {
            if event.click_count >= 2 {
                open_editor(this, kind, &id, window, cx);
            }
        }),
    );
    for (field, col) in columns(app.compact) {
        line = line.child(dt::cell(*col).child(cell(app, row, *field, cx)));
    }
    line
}

fn hash(id: &str, kind: Kind) -> usize {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (id, kind as u8).hash(&mut h);
    h.finish() as usize
}

fn open_editor(
    this: &mut ProxyFilterApp,
    kind: Kind,
    id: &str,
    window: &mut Window,
    cx: &mut Context<ProxyFilterApp>,
) {
    let cfg = this.core.config.read().clone();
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
    cx: &Context<ProxyFilterApp>,
) -> AnyElement {
    let theme = cx.theme();
    match field {
        Field::Name => {
            let (icon, tint) = match row.kind {
                Kind::Group => (AssetIcon::Layers, theme.primary),
                Kind::Chain => (AssetIcon::Link, theme.primary),
                Kind::Node => (AssetIcon::Server, theme.muted_foreground),
            };
            h_flex()
                .min_w_0()
                .items_center()
                .gap_2()
                .child(
                    Icon::new(icon)
                        .with_size(px(14.))
                        .text_color(tint)
                        .flex_shrink_0(),
                )
                .child(div().flex_shrink_0().child(row.name.clone()))
                .when(!row.detail.is_empty(), |c| {
                    c.child(dt::muted(row.detail.clone(), cx))
                })
                .when_some(row.nic.clone(), |c, nic| {
                    c.child(semantic_badge(nic, theme.link, cx))
                })
                .into_any_element()
        }
        Field::Type => {
            let color = match row.tone {
                TypeTone::Strategy => theme.primary,
                TypeTone::Socks => palette::metric_colors(cx).down,
                TypeTone::Http => palette::metric_colors(cx).up,
                TypeTone::Other => theme.muted_foreground,
            };
            semantic_badge(row.type_label.clone(), color, cx)
                .max_w_full()
                .into_any_element()
        }
        Field::Target if !row.choices.is_empty() => member_picker(row, cx).into_any_element(),
        Field::Target if row.kind != Kind::Group => div()
            .min_w_0()
            .truncate()
            .text_ellipsis_middle()
            .text_color(theme.muted_foreground)
            .child(row.target.clone())
            .into_any_element(),
        Field::Target => div()
            .min_w_0()
            .truncate()
            .child(row.target.clone())
            .into_any_element(),
        Field::Status => status(row, cx).into_any_element(),
        Field::Traffic => div()
            .when(row.bytes == 0, |d| d.text_color(theme.muted_foreground))
            .child(format_bytes(row.bytes))
            .into_any_element(),
        Field::Actions => actions(app, row, cx).into_any_element(),
    }
}

/// A coloured dot and one word or latency, the way Argus shows a state.
fn status(row: &ProxyRow, cx: &App) -> Div {
    let theme = cx.theme();
    let color = match row.health {
        Health::Up(_) => theme.success,
        Health::Down => theme.danger,
        Health::Fallback => theme.warning,
        Health::Unknown => theme.muted_foreground,
    };
    h_flex()
        .min_w_0()
        .items_center()
        .gap_1p5()
        .child(div().size(px(7.)).rounded_full().bg(color).flex_shrink_0())
        .child(
            div()
                .min_w_0()
                .truncate()
                .when(matches!(row.health, Health::Unknown), |d| {
                    d.text_color(theme.muted_foreground)
                })
                .child(row.status.clone()),
        )
}

/// Manual groups: the member is chosen right in the row, from a dropdown
/// that matches every other picker in the app.
fn member_picker(row: &ProxyRow, cx: &Context<ProxyFilterApp>) -> impl IntoElement {
    let label = row
        .chosen
        .as_ref()
        .and_then(|id| row.choices.iter().find(|(m, _)| m == id))
        .map_or_else(|| row.target.clone(), |(_, l)| l.clone());
    let choices = row.choices.clone();
    let chosen = row.chosen.clone();
    let group_id = row.id.clone();
    let entity = cx.entity().downgrade();
    div().min_w_0().child(
        control::picker(format!("proxy-member-{}", row.id))
            .dense()
            .text_label(label)
            .tooltip(tr::set_active())
            .picker_menu(move |menu, _, _| {
                let mut menu = menu;
                for (member, label) in &choices {
                    let member = member.clone();
                    let gid = group_id.clone();
                    let entity = entity.clone();
                    menu = menu.item(
                        control::menu_item(label.clone())
                            .checked(chosen.as_deref() == Some(member.as_str()))
                            .on_click(move |_, window, cx| {
                                let _ = entity.update(cx, |this, cx| {
                                    this.select_group_member(
                                        gid.clone(),
                                        member.clone(),
                                        window,
                                        cx,
                                    );
                                });
                            }),
                    );
                }
                menu
            }),
    )
}

fn actions(app: &ProxyFilterApp, row: &ProxyRow, cx: &Context<ProxyFilterApp>) -> Div {
    let key = format!(
        "{}-{}",
        match row.kind {
            Kind::Group => "g",
            Kind::Chain => "c",
            Kind::Node => "n",
        },
        row.id
    );
    let ids = row.probe_ids.clone();
    let probe_tip = match row.kind {
        Kind::Group => tr::probe_group(),
        Kind::Chain => crate::i18n::chains::probe(),
        Kind::Node => tr::probe(),
    };
    let (kind, id) = (row.kind, row.id.clone());
    let confirm = match row.kind {
        Kind::Group => Confirm::DeleteGroup(row.id.clone()),
        Kind::Chain => Confirm::DeleteChain(row.id.clone()),
        Kind::Node => Confirm::DeleteNode(row.id.clone()),
    };
    h_flex()
        .items_center()
        .justify_end()
        .gap_0p5()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(
            dt::icon_action(format!("probe-{key}"), AssetIcon::Activity, probe_tip)
                .disabled(ids.is_empty())
                .on_click(cx.listener(move |this, _, _, cx| {
                    match this.core.probe_all_nodes(&ids) {
                        Ok(n) => this.message(tr::probe_all_started(n)),
                        Err(err) => this.problem(&err),
                    }
                    cx.notify();
                })),
        )
        .child(
            dt::icon_action(format!("edit-{key}"), AssetIcon::SquarePen, common::edit()).on_click(
                cx.listener(move |this, _, window, cx| {
                    open_editor(this, kind, &id, window, cx);
                }),
            ),
        )
        .child(deletion_icon(app, confirm, key, cx))
}
