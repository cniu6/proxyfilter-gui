//! 每个无线适配器一张紧凑卡片：实时连接状态、单行高密度已保存网络表（自动重连开关、
//! 行首六点握把拖动排序与 Ctrl+↑/↓ 调整优先级、已连接高亮徽标、信号与连接/断开按钮）。

use super::render::{action_hint, location_actions, offers_privacy_settings, reason_text};
#[cfg(target_arch = "wasm32")]
use crate::core::wifi::WifiController;
use crate::core::wifi::WifiStatus;
#[cfg(not(target_arch = "wasm32"))]
use crate::gui_bridge::client_wifi::UiWifiController as WifiController;
use crate::i18n::wifi as tr;
use crate::ui::components::{card, hint, horizontal_rule};
use crate::ui::palette;
use crate::ui::tokens::{BODY, CAPTION, ROW_RADIUS};
use crate::ui::widgets::control::ControlExt;
use crate::ui::widgets::pill::semantic_badge;
use crate::ui::widgets::reorder::{self, Step};
use crate::ui::ProxyFilterApp;
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex,
    switch::Switch,
    theme::ActiveTheme,
    v_flex, Disableable, StyledExt,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfilter_engine::wifi::{AdapterSnapshot, AdapterState, SavedNetwork, VisibleNetwork};

const COL_AUTO_W: f32 = 52.;
const COL_PRIO_W: f32 = 68.;
const COL_SIGNAL_W: f32 = 56.;
const COL_ACTION_W: f32 = 76.;

fn is_net_connected(adapter: &AdapterSnapshot, net: &SavedNetwork) -> bool {
    if adapter.state != AdapterState::Connected {
        return false;
    }
    let Some(ssid) = adapter.connected_ssid.as_deref() else {
        return false;
    };
    net.ssid == ssid
        || net.id == ssid
        || net.ssid.eq_ignore_ascii_case(ssid)
        || net.id.eq_ignore_ascii_case(ssid)
}

/// 渲染一个适配器卡片。
pub(in crate::ui) fn adapter_card(
    adapter: &AdapterSnapshot,
    status: &WifiStatus,
    controller: &WifiController,
    cx: &mut Context<ProxyFilterApp>,
) -> Div {
    let theme = cx.theme().clone();
    let pending_action = status.pending_targets.get(&adapter.id);
    let disconnecting = matches!(pending_action, Some(None));
    let connecting_any = matches!(pending_action, Some(Some(_)));

    let (badge_text, badge_color) = if disconnecting {
        (tr::disconnecting().to_owned(), theme.warning)
    } else if connecting_any {
        (tr::connecting().to_owned(), theme.info)
    } else {
        match adapter.state {
            AdapterState::Connected => (
                adapter
                    .connected_ssid
                    .as_deref()
                    .map(tr::connected_to)
                    .unwrap_or_else(|| tr::connected().to_owned()),
                theme.success,
            ),
            AdapterState::Disconnected => (tr::disconnected().to_owned(), theme.muted_foreground),
            AdapterState::Connecting => (tr::connecting().to_owned(), theme.info),
            AdapterState::Unavailable(r) => (
                format!("{} · {}", tr::adapter_unavailable(), reason_text(r)),
                theme.danger,
            ),
        }
    };

    let disconnect_id = adapter.id.clone();
    let can_disconnect = status.capabilities.disconnect
        && adapter.state == AdapterState::Connected
        && !disconnecting;
    let disconnect = Button::new(format!("wifi-disconnect-{}", adapter.id))
        .dense()
        .text_label(if disconnecting {
            tr::disconnecting()
        } else {
            tr::disconnect()
        })
        .when(!status.capabilities.disconnect, |b| {
            b.tooltip(tr::capability_disabled())
        })
        .disabled(!can_disconnect)
        .on_click(cx.listener(move |app, _, _, cx| {
            if let Some(c) = app.wifi.controller_ref() {
                c.disconnect(disconnect_id.clone());
            }
            cx.notify();
        }));

    let head = h_flex()
        .w_full()
        .min_w_0()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap_2()
        .child(
            h_flex()
                .min_w(px(180.))
                .flex_1()
                .flex_wrap()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .text_size(BODY)
                        .font_semibold()
                        .text_color(theme.foreground)
                        .child(adapter.label.clone()),
                )
                .child(semantic_badge(badge_text, badge_color, cx)),
        )
        .child(disconnect);

    let mut card_body = card(cx).gap_2().child(head);
    if let AdapterState::Unavailable(reason) = adapter.state {
        return card_body.child(horizontal_rule(cx)).child(
            v_flex()
                .gap_1()
                .child(
                    div()
                        .text_size(BODY)
                        .font_semibold()
                        .text_color(theme.danger)
                        .child(reason_text(reason)),
                )
                .when_some(action_hint(reason), |box_el, text| {
                    box_el.child(hint(text, cx))
                })
                .when(offers_privacy_settings(reason), |box_el| {
                    box_el.child(location_actions(format!("wifi-privacy-{}", adapter.id), cx))
                }),
        );
    }

    card_body = card_body.child(
        h_flex()
            .w_full()
            .min_w_0()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap_2()
            .child(
                div()
                    .text_size(BODY)
                    .font_semibold()
                    .text_color(theme.foreground)
                    .child(format!(
                        "{} ({})",
                        tr::saved_networks(),
                        adapter.networks.len()
                    )),
            )
            .child(reorder::reorder_hint(tr::priority_hint(), cx)),
    );

    if adapter.networks.is_empty() {
        card_body = card_body.child(hint(tr::no_saved_networks_hint(), cx));
    } else {
        let saved_ids: Vec<&str> = adapter.networks.iter().map(|n| n.id.as_str()).collect();
        let priority_order = visible_priority_order(&order(controller, &adapter.id), &saved_ids);
        let mut networks: Vec<_> = adapter.networks.iter().collect();
        // Prioritized networks come first in exact rank order; among the rest,
        // put the currently connected network at the top so it is always in view.
        networks.sort_by_key(|net| {
            let rank = priority_order
                .iter()
                .position(|id| id == &net.id)
                .unwrap_or(usize::MAX);
            let not_connected = !is_net_connected(adapter, net);
            (rank, not_connected)
        });

        let table_header = h_flex()
            .w_full()
            .min_w_0()
            .h(px(28.))
            .px_2p5()
            .gap_2()
            .items_center()
            .bg(palette::track(cx))
            .border_b_1()
            .border_color(theme.border)
            .text_size(CAPTION)
            .text_color(theme.muted_foreground)
            .child(div().w(reorder::GRIP_SPAN).flex_shrink_0())
            .child(
                div()
                    .w(px(COL_AUTO_W))
                    .flex_shrink_0()
                    .child(tr::col_auto()),
            )
            .child(
                div()
                    .w(px(COL_PRIO_W))
                    .flex_shrink_0()
                    .child(tr::priority()),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(100.))
                    .truncate()
                    .child(tr::col_name()),
            )
            .child(
                div()
                    .w(px(COL_SIGNAL_W))
                    .flex_shrink_0()
                    .child(tr::signal()),
            )
            .child(
                div()
                    .w(px(COL_ACTION_W))
                    .flex_shrink_0()
                    .flex()
                    .justify_end()
                    .child(tr::col_action()),
            );

        let mut list = v_flex()
            .w_full()
            .min_w_0()
            .rounded(ROW_RADIUS)
            .border_1()
            .border_color(theme.border)
            .overflow_hidden()
            .child(table_header);

        let count = networks.len();
        for (index, net) in networks.into_iter().enumerate() {
            let pos = priority_order.iter().position(|id| id == &net.id);
            list = list.child(network_row(
                adapter,
                net,
                pos,
                priority_order.len(),
                index + 1 < count,
                status,
                cx,
            ));
        }
        card_body = card_body.child(list);
    }

    // Only render the unsaved scan section when nearby unsaved networks were
    // actually returned by an OS scan — never nag or clutter the view otherwise.
    let unsaved_visible: Vec<&VisibleNetwork> = adapter
        .visible_networks
        .iter()
        .filter(|n| !n.saved)
        .collect();
    if !unsaved_visible.is_empty() {
        card_body = card_body
            .child(horizontal_rule(cx))
            .child(
                div()
                    .text_size(BODY)
                    .font_semibold()
                    .child(tr::visible_networks_title()),
            )
            .child(visible_table(&unsaved_visible, cx));
    }
    card_body
}

/// 只读周围未保存网络紧凑表。
fn visible_table(networks: &[&VisibleNetwork], cx: &mut Context<ProxyFilterApp>) -> Div {
    let mut rows = v_flex().gap_0p5();
    for net in networks {
        let signal = if net.signal.0 > 0 {
            format!("{}%", net.signal.0)
        } else {
            "—".to_owned()
        };
        rows = rows.child(
            h_flex()
                .w_full()
                .min_w_0()
                .h(px(28.))
                .px_2()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .flex_1()
                        .min_w(px(100.))
                        .truncate()
                        .text_size(BODY)
                        .child(net.ssid.clone()),
                )
                .child(div().flex_shrink_0().child(hint(signal, cx))),
        );
    }
    div().child(rows)
}

/// 单行紧凑已保存网络：自动重连开关、优先级与上下调整、名称与状态胶囊、信号、连接/断开。
fn network_row(
    adapter: &AdapterSnapshot,
    net: &SavedNetwork,
    position: Option<usize>,
    total: usize,
    has_border_bottom: bool,
    status: &WifiStatus,
    cx: &mut Context<ProxyFilterApp>,
) -> Stateful<Div> {
    let theme = cx.theme().clone();
    let active = position.is_some();
    let connected = is_net_connected(adapter, net);
    let pending = status.pending_targets.get(&adapter.id);
    let connecting_this = matches!(pending, Some(Some(target)) if target == &net.id);
    let disconnecting_this = connected && matches!(pending, Some(None));
    let adapter_busy = pending.is_some();

    let key = adapter.id.clone();
    let id = net.id.clone();
    let switch_label = format!(
        "{} · {}",
        if active {
            tr::remove_auto()
        } else {
            tr::add_auto()
        },
        net.ssid
    );
    let auto_switch = Switch::new(format!("wifi-auto-{}-{}", adapter.id, net.id))
        .accessibility_label(switch_label)
        .checked(active)
        .on_change(cx.listener(move |app, next: &bool, _, cx| {
            let want = *next;
            let key = key.clone();
            let id = id.clone();
            app.save_wifi(cx, move |c| {
                let mut list = order(c, &key);
                if want {
                    if !list.contains(&id) {
                        list.push(id);
                    }
                } else {
                    list.retain(|s| s != &id);
                }
                c.set_networks(&key, list)
            });
        }));

    let prio_cell = if let Some(at) = position {
        h_flex()
            .w(px(COL_PRIO_W))
            .flex_shrink_0()
            .items_center()
            .child(
                div()
                    .min_w(px(22.))
                    .text_size(CAPTION)
                    .font_semibold()
                    .text_color(theme.primary)
                    .child(format!("#{}", at + 1)),
            )
    } else {
        h_flex()
            .w(px(COL_PRIO_W))
            .flex_shrink_0()
            .items_center()
            .text_size(CAPTION)
            .text_color(theme.muted_foreground)
            .child("—")
    };

    let signal_text = if net.signal.0 > 0 {
        format!("{}%", net.signal.0)
    } else {
        "—".to_owned()
    };

    let action_id = adapter.id.clone();
    let action_net = net.id.clone();
    let button_label = if disconnecting_this {
        tr::disconnecting()
    } else if connected {
        tr::disconnect()
    } else if connecting_this {
        tr::connecting()
    } else {
        tr::connect()
    };
    let button_disabled = adapter_busy
        || if connected {
            !status.capabilities.disconnect
        } else {
            !status.capabilities.connect_saved
        };
    let action_btn = Button::new(format!("wifi-connect-{}-{}", adapter.id, net.id))
        .dense()
        .when(connected && !disconnecting_this, |b| b.danger())
        .text_label(button_label)
        .disabled(button_disabled)
        .on_click(cx.listener(move |app, _, _, cx| {
            if let Some(c) = app.wifi.controller_ref() {
                if connected {
                    c.disconnect(action_id.clone());
                } else {
                    c.connect(action_id.clone(), action_net.clone());
                }
            }
            cx.notify();
        }));

    let mut name_cell = h_flex()
        .flex_1()
        .min_w(px(100.))
        .items_center()
        .gap_2()
        .child(
            div()
                .min_w_0()
                .truncate()
                .text_size(BODY)
                .when(connected, |d| d.font_semibold())
                .text_color(theme.foreground)
                .child(net.ssid.clone()),
        );
    if disconnecting_this {
        name_cell = name_cell.child(semantic_badge(tr::disconnecting(), theme.warning, cx));
    } else if connected {
        name_cell = name_cell.child(semantic_badge(tr::connected(), theme.success, cx));
    } else if connecting_this {
        name_cell = name_cell.child(semantic_badge(tr::connecting(), theme.info, cx));
    }

    let saved_all: Vec<String> = adapter.networks.iter().map(|n| n.id.clone()).collect();
    let adapter_key = adapter.id.clone();
    let target = net.id.clone();
    let key_adapter = adapter.id.clone();
    let key_net = net.id.clone();
    let can_drop_adapter = adapter.id.clone();
    let over_adapter = adapter.id.clone();
    let saved_for_keys = saved_all.clone();
    let saved_for_drop = saved_all.clone();
    let saved_for_top = saved_all;
    let top_adapter = adapter.id.clone();
    let line_adapter = adapter.id.clone();
    let focus_ring = theme.ring;
    let hover_bg = theme.secondary_hover;
    let grip_cell = if active {
        div()
            .w(reorder::GRIP_SPAN)
            .flex_shrink_0()
            .flex()
            .items_center()
            .child(reorder::grip(cx))
    } else {
        div().w(reorder::GRIP_SPAN).flex_shrink_0()
    };

    h_flex()
        .id(format!("wifi-row-{adapter_key}-{target}"))
        .w_full()
        .min_w_0()
        .min_h(px(34.))
        .px_2p5()
        .py_1()
        .gap_2()
        .items_center()
        .when(connected, |row| {
            row.bg(palette::status_tint(theme.success, theme.is_dark()))
        })
        .when(!connected, |row| row.hover(move |s| s.bg(hover_bg)))
        .when(has_border_bottom, |row| {
            row.border_b_1().border_color(theme.border)
        })
        .when_some(position.filter(|_| active), |row, at| {
            let from = at;
            row.tab_index(0)
                .focus_visible(move |s| s.border_1().border_color(focus_ring))
                .on_key_down(cx.listener(move |app, event: &KeyDownEvent, window, cx| {
                    let to = match reorder::step_from(event, cx) {
                        Some(Step::Up) if at > 0 => at - 1,
                        Some(Step::Down) if at + 1 < total => at + 1,
                        Some(_) => {
                            cx.stop_propagation();
                            window.prevent_default();
                            return;
                        }
                        None => return,
                    };
                    reorder(app, &key_adapter, &key_net, to, &saved_for_keys, cx);
                    cx.stop_propagation();
                    window.prevent_default();
                    cx.notify();
                }))
                .on_drag(
                    Drag {
                        adapter: adapter_key.clone(),
                        from,
                        id: target.clone(),
                        name: net.ssid.clone(),
                    },
                    |drag, _, _, cx| cx.new(|_| drag.clone()),
                )
                .can_drop(move |dragged, _, _| {
                    dragged
                        .downcast_ref::<Drag>()
                        .is_some_and(|d| d.adapter == can_drop_adapter)
                })
                .drag_over::<Drag>(move |style, drag, _, cx| {
                    if drag.adapter == over_adapter {
                        reorder::drop_style(style, drag.from, at, cx)
                    } else {
                        style
                    }
                })
                .on_drop::<Drag>(cx.listener(move |app, drag: &Drag, _, cx| {
                    if drag.adapter == adapter_key && drag.id != target {
                        let to = reorder::landing(drag.from, at + 1);
                        reorder(app, &adapter_key, &drag.id, to, &saved_for_drop, cx);
                    }
                }))
        })
        .map(|row| match position.filter(|_| active) {
            Some(at) => reorder::drop_zones::<Drag>(
                row,
                at == 0,
                move |drag| {
                    let lands = drag.adapter == line_adapter && drag.from != at;
                    lands.then_some(reorder::Line::Below)
                },
                cx.listener(move |app, drag: &Drag, _, cx| {
                    if drag.adapter == top_adapter {
                        reorder(app, &top_adapter, &drag.id, 0, &saved_for_top, cx);
                    }
                }),
            ),
            None => row,
        })
        .child(grip_cell)
        .child(
            div()
                .id(format!("wifi-auto-slot-{}-{}", adapter.id, net.id))
                .w(px(COL_AUTO_W))
                .flex_shrink_0()
                .flex()
                .items_center()
                .child(reorder::shield(auto_switch)),
        )
        .child(prio_cell)
        .child(name_cell)
        .child(
            div()
                .w(px(COL_SIGNAL_W))
                .flex_shrink_0()
                .text_size(CAPTION)
                .text_color(if net.signal.0 > 0 {
                    theme.foreground
                } else {
                    theme.muted_foreground
                })
                .child(signal_text),
        )
        .child(
            div()
                .id(format!("wifi-act-slot-{}-{}", adapter.id, net.id))
                .w(px(COL_ACTION_W))
                .flex_shrink_0()
                .flex()
                .justify_end()
                .child(reorder::shield(action_btn)),
        )
}

#[derive(Clone)]
struct Drag {
    adapter: String,
    from: usize,
    id: String,
    name: String,
}
impl Render for Drag {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        reorder::preview_frame(cx).child(
            h_flex()
                .min_w(px(160.))
                .h(px(30.))
                .px_2()
                .gap_2()
                .items_center()
                .text_size(BODY)
                .text_color(cx.theme().foreground)
                .child(reorder::grip(cx))
                .child(self.name.clone()),
        )
    }
}

fn order(controller: &WifiController, adapter: &str) -> Vec<String> {
    controller
        .config()
        .adapters
        .into_iter()
        .find(|a| a.id == adapter)
        .map(|a| a.networks)
        .unwrap_or_default()
}

fn visible_priority_order(stored: &[String], saved_ids: &[&str]) -> Vec<String> {
    stored
        .iter()
        .filter(|id| saved_ids.contains(&id.as_str()))
        .cloned()
        .collect()
}

fn reorder_visible_ids(
    stored: &[String],
    saved_ids: &[&str],
    network: &str,
    to: usize,
) -> Vec<String> {
    let mut visible = visible_priority_order(stored, saved_ids);
    let Some(from) = visible.iter().position(|id| id == network) else {
        return stored.to_vec();
    };
    let moved = visible.remove(from);
    visible.insert(to.min(visible.len()), moved);
    let mut iter = visible.into_iter();
    stored
        .iter()
        .map(|id| {
            if saved_ids.contains(&id.as_str()) {
                iter.next().unwrap_or_else(|| id.clone())
            } else {
                id.clone()
            }
        })
        .collect()
}

fn reorder(
    app: &mut ProxyFilterApp,
    adapter: &str,
    network: &str,
    to: usize,
    saved_ids: &[String],
    cx: &mut Context<ProxyFilterApp>,
) {
    let adapter_id = adapter.to_owned();
    let network = network.to_owned();
    let saved_ids = saved_ids.to_vec();
    app.save_wifi(cx, move |c| {
        let stored = order(c, &adapter_id);
        let ids = if saved_ids.is_empty() {
            let mut raw = stored;
            if let Some(from) = raw.iter().position(|id| id == &network) {
                let moved = raw.remove(from);
                raw.insert(to.min(raw.len()), moved);
            }
            raw
        } else {
            let refs: Vec<&str> = saved_ids.iter().map(String::as_str).collect();
            reorder_visible_ids(&stored, &refs, &network, to)
        };
        c.set_networks(&adapter_id, ids)
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[core::prelude::v1::test]
    fn forgotten_os_profiles_do_not_create_priority_gaps_or_noop_steps() {
        let stored = vec!["A".to_owned(), "B_forgotten".to_owned(), "C".to_owned()];
        let saved = ["A", "C"];
        assert_eq!(visible_priority_order(&stored, &saved), vec!["A", "C"]);
        assert_eq!(
            reorder_visible_ids(&stored, &saved, "A", 1),
            vec!["C", "B_forgotten", "A"]
        );
        assert_eq!(
            reorder_visible_ids(&stored, &saved, "C", 0),
            vec!["C", "B_forgotten", "A"]
        );
        assert_eq!(reorder_visible_ids(&stored, &saved, "UNKNOWN", 0), stored);
    }
}
