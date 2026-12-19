//! The proxies table on `widgets::dense_table`: groups and nodes in one
//! virtual list with the same row height as the rules and connections tables.
//! Selection is keyed by stable ids and survives filtering; the leading
//! checkbox, drag-to-group and refresh actions have toolbar equivalents.
//! Rows reorder by dragging the leading grip or with Ctrl+Up/Down.
use super::rows::{self, Health, Kind, ProxyRow, TypeTone};
use super::{batch, tr};
use crate::format::format_bytes;
use crate::i18n::{common, connections as conn_tr};
use crate::ui::chain_draft::ChainDraft;
use crate::ui::controls::deletion_icon;
use crate::ui::node_draft::{GroupDraft, NodeDraft};
use crate::ui::widgets::control::{self, ControlExt};
use crate::ui::widgets::dense_table::{self as dt, Col};
use crate::ui::widgets::pill::semantic_badge;
use crate::ui::widgets::reorder;
use crate::ui::{palette, tokens, Confirm, ProxyFilterApp};
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::{
    h_flex, theme::ActiveTheme, tooltip::Tooltip, Disableable, Icon, IconName, Sizable,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::collections::HashMap;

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

const WIDE: [(Field, Col); 9] = [
    (Field::Check, Col::fixed(46.)),
    (Field::Name, Col::grow_by(105., 1.5)),
    (Field::Type, Col::fixed(124.)),
    (Field::Target, Col::grow_by(105., 1.3)),
    (Field::Server, Col::grow(136.)),
    (Field::Exit, Col::grow(136.)),
    (Field::Status, Col::fixed(102.)),
    (Field::Traffic, Col::fixed(92.).end()),
    (Field::Actions, Col::fixed(126.).end()),
];
const MIDDLE: [(Field, Col); 7] = [
    (Field::Check, Col::fixed(46.)),
    (Field::Name, Col::grow_by(98., 1.1)),
    (Field::Target, Col::grow(100.)),
    (Field::Server, Col::grow(121.)),
    (Field::Exit, Col::grow(115.)),
    (Field::Status, Col::fixed(98.)),
    (Field::Actions, Col::fixed(126.).end()),
];
const NARROW: [(Field, Col); 6] = [
    (Field::Check, Col::fixed(46.)),
    (Field::Name, Col::grow_by(98., 1.3)),
    (Field::Server, Col::grow(112.)),
    (Field::Exit, Col::grow(108.)),
    (Field::Status, Col::fixed(90.)),
    (Field::Actions, Col::fixed(126.).end()),
];

fn columns(app: &ProxyFilterApp) -> &'static [(Field, Col)] {
    if app.compact {
        &NARROW
    } else if app.wide {
        &WIDE
    } else {
        &MIDDLE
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
    let ips = |id: &str| {
        let info = app.core.node_ips(id);
        (info.v4, info.v6, info.running, info.failed)
    };
    let server_ips = |id: &str| app.core.node_server_ips(id);
    rows::build_all(
        &cfg.proxies,
        &cfg.proxy_groups,
        &cfg.proxy_chains,
        app.proxy_filter,
        &nics,
        &app.snapshot.per_proxy_bytes,
        rows::Lookups {
            probe: |id: &str| app.core.probe_status(id),
            ips,
            server_ips,
        },
    )
}

/// Payload for dragging a row. Dropped on a row of the same kind it reorders
/// that list (the selected block moves together); dropped on a group of
/// another kind it joins the group. Both have keyboard or toolbar
/// equivalents: Ctrl+Up/Down on a focused row and the group picker.
#[derive(Clone)]
struct DragProxy {
    revision: u64,
    kind: Kind,
    index: usize,
    id: String,
    name: String,
}

struct DraggedProxy(DragProxy);

impl Render for DraggedProxy {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // 外框与所有拖动排序的预览一致（握把 + 名称）。
        reorder::preview_frame(cx).child(
            h_flex()
                .min_w(px(160.))
                .h(px(30.))
                .px_2()
                .gap_2()
                .items_center()
                .text_size(tokens::BODY)
                .text_color(cx.theme().foreground)
                .child(reorder::grip(cx))
                .child(self.0.name.clone()),
        )
    }
}

pub(super) fn render(
    app: &ProxyFilterApp,
    rows: Vec<ProxyRow>,
    cx: &Context<ProxyFilterApp>,
) -> Div {
    let cols = columns(app);
    let labels = cols
        .iter()
        .map(|(field, _)| {
            if matches!(field, Field::Server | Field::Exit) {
                let exits = matches!(field, Field::Exit);
                let label = if exits {
                    tr::col_exit()
                } else {
                    tr::col_server()
                };
                let tooltip = if exits {
                    tr::refresh_visible_exits()
                } else {
                    tr::refresh_servers()
                };
                let revision = app.core.config_revision();
                return h_flex()
                    .min_w_0()
                    .items_center()
                    .gap_1()
                    .child(dt::label(label))
                    .child(control::refresh_button(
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
                    .into_any_element();
            }
            dt::label(match field {
                Field::Check => "",
                Field::Name => tr::col_name(),
                Field::Type => tr::col_type(),
                Field::Target => conn_tr::target(),
                Field::Server | Field::Exit => unreachable!(),
                Field::Status => conn_tr::col_state(),
                Field::Traffic => tr::col_traffic(),
                Field::Actions => "",
            })
        })
        .collect();
    let plain: Vec<Col> = cols.iter().map(|(_, c)| *c).collect();
    let frame = dt::frame(cx)
        .min_h(px(132.))
        .child(dt::header(&plain, labels, cx));
    if rows.is_empty() {
        let (title, detail) = if app.core.config.read().proxies.is_empty()
            && app.core.config.read().proxy_groups.is_empty()
            && app.core.config.read().proxy_chains.is_empty()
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
    let rows = std::rc::Rc::new(rows);
    frame
        .child(dt::body(
            "proxy-rows",
            rows.len(),
            &app.proxy_scroll,
            cx,
            move |this, range, _, cx| {
                range
                    .filter_map(|ix| rows.get(ix).map(|row| (ix, row)))
                    .map(|(ix, row)| row_el(this, row, ix, cx).into_any_element())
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

fn row_el(
    app: &ProxyFilterApp,
    row: &ProxyRow,
    index: usize,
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
    let mut line = dt::row(("proxy-row", hash(&row.id, kind)), selected, false, cx)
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
            let ids = this.visible_ids();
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
    line = line.on_drag(
        DragProxy {
            revision: app.core.config_revision(),
            kind,
            index,
            id: row.id.clone(),
            name: row.name.clone(),
        },
        move |drag, _, _, cx| cx.new(|_| DraggedProxy(drag.clone())),
    );
    if kind == Kind::Group {
        let label = tr::group_drop_a11y(row.name.clone());
        line = line.aria_label(format!("{aria} · {label}"));
    }
    let target = row.id.clone();
    line = line
        .drag_over::<DragProxy>(move |style, dragged, _, cx| {
            if dragged.kind == kind {
                reorder::drop_style(style, dragged.index, index, cx)
            } else if kind == Kind::Group {
                style
                    .border_2()
                    .border_color(cx.theme().primary)
                    .bg(cx.theme().primary.opacity(0.10))
            } else {
                style
            }
        })
        .on_drop::<DragProxy>(cx.listener(move |this, dragged: &DragProxy, window, cx| {
            if dragged.revision != this.core.config_revision()
                || this.active_tab != crate::ui::NavTab::Proxies
                || dragged.id == target
            {
                return;
            }
            if dragged.kind == kind {
                this.run_move_to(&dragged.id, &target, window, cx);
            } else if kind == Kind::Group {
                this.node_batch.sync_revision(this.core.config_revision());
                let ids = if this.node_batch.is_selected(&dragged.id) {
                    this.node_batch.selected_ids()
                } else {
                    vec![dragged.id.clone()]
                };
                this.add_ids_to_group(&ids, &target, window, cx);
            }
        }));
    for (field, col) in columns(app) {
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
        Field::Server => address_cell(row, false, cx).into_any_element(),
        Field::Exit => address_cell(row, true, cx).into_any_element(),
        Field::Status => status(row, cx).into_any_element(),
        Field::Traffic => div()
            .when(row.bytes == 0, |d| d.text_color(theme.muted_foreground))
            .child(format_bytes(row.bytes))
            .into_any_element(),
        Field::Actions => actions(row, cx).into_any_element(),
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

fn address_cell(row: &ProxyRow, exits: bool, cx: &App) -> Stateful<Div> {
    let full = addresses(row, exits);
    let label = if exits {
        tr::col_exit()
    } else {
        tr::col_server()
    };
    let tip = format!("{label} · {full}");
    let (v4, v6) = if exits {
        (row.v4, row.v6)
    } else {
        (row.server_v4, row.server_v6)
    };
    let text = if exits && (row.ip_running || row.ip_failed) {
        full
    } else {
        match (v4, v6) {
            (Some(a), Some(_)) => format!("{a} +1"),
            (Some(a), None) => a.to_string(),
            (None, Some(a)) => a.to_string(),
            _ => full,
        }
    };
    div()
        .id(SharedString::from(format!(
            "proxy-address-{exits}-{}",
            row.id
        )))
        .role(Role::Label)
        .aria_value(tr::server_a11y(row.name.clone(), tip.clone()))
        .min_w_0()
        .truncate()
        .text_ellipsis_middle()
        .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
        .when(v4.is_none() && v6.is_none(), |el| {
            el.text_color(cx.theme().muted_foreground)
        })
        .child(text)
}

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

fn actions(row: &ProxyRow, cx: &Context<ProxyFilterApp>) -> Div {
    let key = format!(
        "{}-{}",
        match row.kind {
            Kind::Group => "g",
            Kind::Chain => "c",
            Kind::Node => "n",
        },
        row.id
    );
    let probe_id = row.id.clone();
    let probe_tip = match row.kind {
        Kind::Group => tr::probe_group(),
        Kind::Chain => crate::i18n::chains::probe(),
        Kind::Node => tr::probe(),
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
        .items_center()
        .justify_end()
        .gap_0p5()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(
            dt::icon_action(format!("probe-{key}"), AssetIcon::Activity, probe_tip)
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
            .disabled(row.ip_running || row.kind == Kind::Chain),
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
