//! 每个无线适配器一张卡：状态、已保存网络的优先级调整、信号/可见性，以及
//! 显式的连接/断开操作。所有操作都经控制器在后台执行，不接受密码输入。

use super::render::reason_text;
use crate::i18n::wifi as tr;
use crate::ui::components::{card, hint, horizontal_rule};
use crate::ui::tokens::BODY;
use crate::ui::widgets::control::ControlExt;
use crate::ui::ProxyFilterApp;
use gpui_kit::component::{button::Button, Selectable};
use gpui_kit::component::{h_flex, theme::ActiveTheme, v_flex, Disableable, IconName, StyledExt};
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
        .disabled(
            !status.enabled
                || !status.capabilities.disconnect
                || adapter.state != AdapterState::Connected,
        )
        .on_click(cx.listener(move |app, _, _, cx| {
            if let Some(c) = app.wifi.controller_ref() {
                c.disconnect(disconnect_id.clone());
            }
            cx.notify();
        }));

    let head = h_flex()
        .items_center()
        .justify_between()
        .gap_2()
        .child(
            v_flex()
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
    card_body = card_body
        .child(
            div()
                .text_size(BODY)
                .font_semibold()
                .child(tr::saved_networks()),
        )
        .child(hint(tr::priority_hint(), cx));
    if adapter.networks.is_empty() {
        card_body = card_body.child(hint(tr::no_saved_networks_hint(), cx));
    } else {
        let priority_order = order(controller, &adapter.id);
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
    // or priority action. This is the read-only OS scan view users expect.
    card_body
        .child(horizontal_rule(cx))
        .child(
            div()
                .text_size(BODY)
                .font_semibold()
                .child(tr::visible_networks_title()),
        )
        .child(hint(tr::visible_networks_hint(), cx))
        .child(visible_table(&adapter.visible_networks, cx))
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
                .items_center()
                .justify_between()
                .gap_2()
                .py_0p5()
                .child(div().text_size(BODY).min_w_0().child(net.ssid.clone()))
                .child(hint(
                    if flags.is_empty() {
                        format!("{} {}", tr::signal(), signal)
                    } else {
                        format!("{} {} · {}", tr::signal(), signal, flags)
                    },
                    cx,
                )),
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
    let visibility = if net.visible {
        tr::visible()
    } else {
        tr::hidden()
    };
    let connected = adapter.state == AdapterState::Connected
        && adapter.connected_ssid.as_deref() == Some(net.ssid.as_str());

    let up_id = adapter.id.clone();
    let up_net = net.id.clone();
    let up = Button::new(format!("wifi-up-{}-{}", adapter.id, net.id))
        .icon(IconName::ArrowUp)
        .accessibility_label(format!("{} · {}", tr::move_up(), net.ssid))
        .dense()
        .disabled(position.is_none_or(|n| n == 0))
        .on_click(cx.listener(move |app, _, _, cx| {
            reorder(
                app,
                &up_id,
                &up_net,
                position.unwrap_or(0).saturating_sub(1),
                cx,
            );
            cx.notify();
        }));
    let down_id = adapter.id.clone();
    let down_net = net.id.clone();
    let down = Button::new(format!("wifi-down-{}-{}", adapter.id, net.id))
        .icon(IconName::ArrowDown)
        .accessibility_label(format!("{} · {}", tr::move_down(), net.ssid))
        .dense()
        .disabled(position.is_none_or(|n| n + 1 == total))
        .on_click(cx.listener(move |app, _, _, cx| {
            reorder(app, &down_id, &down_net, position.unwrap_or(0) + 1, cx);
            cx.notify();
        }));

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
            !status.enabled
                || !net.visible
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
    h_flex()
        .id(format!("wifi-row-{adapter_key}-{target}"))
        .when(active, |row| {
            row.on_drag(
                Drag {
                    adapter: adapter_key.clone(),
                    id: target.clone(),
                    name: net.ssid.clone(),
                },
                |drag, _, _, cx| cx.new(|_| drag.clone()),
            )
            .drag_over::<Drag>(|style, _, _, cx| {
                style.border_t_1().border_color(cx.theme().primary)
            })
            .on_drop::<Drag>(cx.listener(move |app, drag: &Drag, _, cx| {
                if drag.adapter == adapter_key && drag.id != target {
                    reorder(app, &adapter_key, &drag.id, position.unwrap_or(0), cx);
                }
            }))
        })
        .items_center()
        .gap_2()
        .py_1()
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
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
        .child(enable)
        .child(h_flex().gap_1().child(up).child(down))
        .child(connect)
}

#[derive(Clone)]
struct Drag {
    adapter: String,
    id: String,
    name: String,
}
impl Render for Drag {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_2()
            .py_1()
            .bg(cx.theme().popover)
            .child(self.name.clone())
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

fn reorder(
    app: &mut ProxyFilterApp,
    adapter: &str,
    network: &str,
    to: usize,
    cx: &mut Context<ProxyFilterApp>,
) {
    let adapter = adapter.to_owned();
    let network = network.to_owned();
    app.save_wifi(cx, move |c| {
        let mut ids = order(c, &adapter);
        if let Some(from) = ids.iter().position(|id| id == &network) {
            let moved = ids.remove(from);
            ids.insert(to.min(ids.len()), moved);
        }
        c.set_networks(&adapter, ids)
    });
}
