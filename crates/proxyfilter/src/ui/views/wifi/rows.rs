//! 每个无线适配器一张卡：状态、已保存网络的优先级调整、信号/可见性，以及
//! 显式的连接/断开操作。所有操作都经控制器在后台执行，不接受密码输入。

use super::render::{
    action_hint, location_actions, location_blocker_text, offers_privacy_settings, reason_text,
};
use crate::i18n::wifi as tr;
use crate::ui::components::{card, hint, horizontal_rule};
use crate::ui::tokens::BODY;
use crate::ui::widgets::control::ControlExt;
use crate::ui::widgets::reorder::{self, Step};
use crate::ui::ProxyFilterApp;
use gpui_kit::component::{button::Button, Selectable};
use gpui_kit::component::{h_flex, theme::ActiveTheme, v_flex, Disableable, StyledExt};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfilter_engine::wifi::{AdapterSnapshot, AdapterState, SavedNetwork, VisibleNetwork};

use crate::core::wifi::{WifiController, WifiStatus};

/// 渲染一个适配器卡片。
pub(in crate::ui) fn adapter_card(
    adapter: &AdapterSnapshot,
    status: &WifiStatus,
    controller: &WifiController,
    cx: &mut Context<ProxyFilterApp>,
) -> Div {
    let theme = cx.theme().clone();
    let state_label = match adapter.state {
        AdapterState::Connected => adapter
            .connected_ssid
            .as_deref()
            .map(tr::connected_to)
            .unwrap_or_else(|| tr::connected().to_owned()),
        AdapterState::Disconnected => tr::disconnected().to_owned(),
        AdapterState::Connecting => tr::connecting().to_owned(),
        AdapterState::Unavailable(r) => {
            format!("{} · {}", tr::adapter_unavailable(), reason_text(r))
        }
    };
    let disconnect_id = adapter.id.clone();
    let disconnect = Button::new(format!("wifi-disconnect-{}", adapter.id))
        .text_label(tr::disconnect())
        .when(!status.capabilities.disconnect, |b| {
            b.tooltip(tr::capability_disabled())
        })
        .disabled(!status.capabilities.disconnect || adapter.state != AdapterState::Connected)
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
            v_flex()
                .min_w(px(180.))
                .flex_1()
                .gap_0p5()
                .child(
                    div()
                        .text_size(BODY)
                        .font_semibold()
                        .text_color(theme.foreground)
                        .child(adapter.label.clone()),
                )
                .child(hint(format!("{}: {}", tr::state(), state_label), cx)),
        )
        // The adapter-level disconnect sits beside the adapter name, not as a
        // full-width bar under it.
        .child(disconnect);

    let mut card_body = card(cx).child(head).child(horizontal_rule(cx));
    if let AdapterState::Unavailable(reason) = adapter.state {
        return card_body.child(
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
    let scan_restricted = adapter.scan_restricted;
    card_body = card_body
        .child(
            div()
                .text_size(BODY)
                .font_semibold()
                .child(if scan_restricted.is_some() {
                    tr::saved_networks_unscanned()
                } else {
                    tr::saved_networks()
                }),
        )
        .child(hint(tr::priority_hint(), cx));
    if adapter.networks.is_empty() {
        card_body = card_body.child(hint(tr::no_saved_networks_hint(), cx));
    } else {
        let saved_ids: Vec<&str> = adapter.networks.iter().map(|n| n.id.as_str()).collect();
        let priority_order = visible_priority_order(&order(controller, &adapter.id), &saved_ids);
        let mut networks: Vec<_> = adapter.networks.iter().collect();
        networks.sort_by_key(|net| {
            priority_order
                .iter()
                .position(|id| id == &net.id)
                .unwrap_or(usize::MAX)
        });
        for (index, net) in networks.into_iter().enumerate() {
            let pos = priority_order.iter().position(|id| id == &net.id);
            card_body = card_body.child(network_row(
                adapter,
                net,
                pos,
                priority_order.len(),
                status,
                cx,
            ));
            if index + 1 < adapter.networks.len() {
                card_body = card_body.child(horizontal_rule(cx));
            }
        }
    }
    // Visible networks are informational: saved rows are duplicated here only
    // to show signal/saved/connected state; unsaved rows never get a connect
    // or priority action. When OS scanning is blocked by privacy permissions,
    // show a targeted notice here without locking saved networks above.
    card_body = card_body
        .child(horizontal_rule(cx))
        .child(
            div()
                .text_size(BODY)
                .font_semibold()
                .child(tr::visible_networks_title()),
        )
        .child(hint(tr::visible_networks_hint(), cx));
    if let Some(reason) = scan_restricted {
        let blocker = crate::system::location_blocker().and_then(location_blocker_text);
        let detail = blocker
            .or_else(|| action_hint(reason))
            .unwrap_or_else(tr::scan_restricted_hint);
        card_body.child(
            v_flex()
                .w_full()
                .min_w_0()
                .gap_1()
                .p_2()
                .rounded(crate::ui::tokens::ROW_RADIUS)
                .bg(crate::ui::palette::status_tint(
                    theme.warning,
                    theme.is_dark(),
                ))
                .border_1()
                .border_color(theme.warning.opacity(0.36))
                .child(
                    div()
                        .text_size(BODY)
                        .font_medium()
                        .text_color(theme.foreground)
                        .child(tr::scan_restricted_title()),
                )
                .child(hint(detail, cx))
                .when(offers_privacy_settings(reason), |box_el| {
                    box_el.child(location_actions(format!("wifi-scan-{}", adapter.id), cx))
                }),
        )
    } else {
        card_body.child(visible_table(&adapter.visible_networks, cx))
    }
}

/// 只读可见网络表：名称、信号、是否保存、是否连接。未保存项没有连接按钮。
fn visible_table(networks: &[VisibleNetwork], cx: &mut Context<ProxyFilterApp>) -> Div {
    if networks.is_empty() {
        return div().child(hint(tr::no_visible_networks_hint(), cx));
    }
    let mut rows = v_flex().gap_0p5();
    for net in networks {
        let signal = if net.signal.0 > 0 {
            format!("{}%", net.signal.0)
        } else {
            tr::signal_unknown().to_owned()
        };
        let flags = [
            if net.saved {
                tr::saved_yes()
            } else {
                tr::saved_no()
            },
            if net.connected {
                tr::connected_yes()
            } else {
                ""
            },
        ]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" · ");
        rows = rows.child(
            h_flex()
                .w_full()
                .min_w_0()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap_2()
                .py_0p5()
                .child(
                    div()
                        .flex_1()
                        .min_w(px(120.))
                        .text_size(BODY)
                        .child(net.ssid.clone()),
                )
                .child(div().flex_shrink_0().max_w_full().child(hint(
                    if flags.is_empty() {
                        format!("{} {}", tr::signal(), signal)
                    } else {
                        format!("{} {} · {}", tr::signal(), signal, flags)
                    },
                    cx,
                ))),
        );
    }
    div().child(rows)
}

/// 单行已保存网络：优先级、信号、可见性、连接操作。
fn network_row(
    adapter: &AdapterSnapshot,
    net: &SavedNetwork,
    position: Option<usize>,
    total: usize,
    status: &WifiStatus,
    cx: &mut Context<ProxyFilterApp>,
) -> Stateful<Div> {
    let priority = position
        .map(|n| (n + 1).to_string())
        .unwrap_or_else(|| "—".to_owned());
    let active = position.is_some();
    let key = adapter.id.clone();
    let id = net.id.clone();
    let enable = Button::new(format!("wifi-priority-{}-{}", key, id))
        .dense()
        .selected(active)
        .text_label(if active {
            tr::remove_auto()
        } else {
            tr::add_auto()
        })
        .accessibility_label(format!(
            "{} · {}",
            if active {
                tr::remove_auto()
            } else {
                tr::add_auto()
            },
            net.ssid
        ))
        .on_click(cx.listener(move |app, _, _, cx| {
            let key = key.clone();
            let id = id.clone();
            app.save_wifi(cx, move |c| {
                let mut list = order(c, &key);
                if active {
                    list.retain(|s| s != &id);
                } else if !list.contains(&id) {
                    list.push(id);
                }
                c.set_networks(&key, list)
            });
        }));
    let signal = if net.signal.0 > 0 {
        format!("{}%", net.signal.0)
    } else {
        tr::signal_unknown().to_owned()
    };
    let unscanned = adapter.scan_restricted.is_some();
    let visibility = if net.visible {
        tr::visible()
    } else if unscanned {
        tr::unscanned_connectable()
    } else {
        tr::hidden()
    };
    let connected = adapter.state == AdapterState::Connected
        && adapter.connected_ssid.as_deref() == Some(net.ssid.as_str());

    let action_id = adapter.id.clone();
    let action_net = net.id.clone();
    let connect = Button::new(format!("wifi-connect-{}-{}", adapter.id, net.id))
        .text_label(if connected {
            tr::disconnect()
        } else {
            tr::connect()
        })
        .when(!status.capabilities.connect_saved, |b| {
            b.tooltip(tr::capability_disabled())
        })
        .disabled(
            (!net.visible && !unscanned)
                || !status.capabilities.connect_saved
                || (connected && !status.capabilities.disconnect),
        )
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

    let adapter_key = adapter.id.clone();
    let target = net.id.clone();
    let key_adapter = adapter.id.clone();
    let key_net = net.id.clone();
    let saved_for_keys: Vec<String> = adapter.networks.iter().map(|n| n.id.clone()).collect();
    let saved_for_drop = saved_for_keys.clone();
    // 只有已加入自动连接的网络有先后：这些行显示握把，可拖动，
    // 也可在获得焦点后按 Ctrl + ↑/↓ 移动一格。未加入的行留出同宽空位以对齐。
    let grip = reorder::grip(cx).when(!active, |g| g.opacity(0.));
    let focus_ring = cx.theme().ring;
    h_flex()
        .id(format!("wifi-row-{adapter_key}-{target}"))
        .w_full()
        .min_w_0()
        .flex_wrap()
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
                .drag_over::<Drag>(move |style, drag, _, cx| {
                    reorder::drop_style(style, drag.from, at, cx)
                })
                .on_drop::<Drag>(cx.listener(move |app, drag: &Drag, _, cx| {
                    if drag.adapter == adapter_key && drag.id != target {
                        reorder(app, &adapter_key, &drag.id, at, &saved_for_drop, cx);
                    }
                }))
        })
        .items_center()
        .gap_2()
        .py_1()
        .rounded(crate::ui::tokens::ROW_RADIUS)
        .child(grip)
        .child(
            v_flex()
                .flex_1()
                .min_w(px(160.))
                .gap_0p5()
                .child(
                    div()
                        .text_size(BODY)
                        .text_color(cx.theme().foreground)
                        .child(net.ssid.clone()),
                )
                .child(hint(
                    format!(
                        "{} {} · {} {} · {} {}",
                        tr::priority(),
                        priority,
                        tr::signal(),
                        signal,
                        tr::visibility(),
                        visibility,
                    ),
                    cx,
                )),
        )
        .child(
            h_flex()
                .flex_shrink_0()
                .flex_wrap()
                .max_w_full()
                .items_center()
                .gap_2()
                .child(enable)
                .child(connect),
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
    // Write the reordered visible items back into their own slots so profiles
    // not in the render-time snapshot (concurrently added or temporarily unseen)
    // are never silently dropped.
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
        // Ctrl+Down on `A` (`to = 1` in visible order) moves `A` past `C` while keeping `B_forgotten`.
        assert_eq!(
            reorder_visible_ids(&stored, &saved, "A", 1),
            vec!["C", "B_forgotten", "A"]
        );
        // Ctrl+Up on `C` (`to = 0` in visible order) moves `C` before `A` while keeping `B_forgotten`.
        assert_eq!(
            reorder_visible_ids(&stored, &saved, "C", 0),
            vec!["C", "B_forgotten", "A"]
        );
        // Missing target is a no-op and never truncates stored profiles.
        assert_eq!(reorder_visible_ids(&stored, &saved, "UNKNOWN", 0), stored);
    }
}
