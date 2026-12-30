//! Port occupancy page: composes the toolbar, inline filter actions, filling
//! table and detail panel. All copy comes from the catalog and every control is
//! wired.
use super::{filters, table, tr};
use crate::ui::app_icons;
use crate::ui::components::{card, hint, section_header};
use crate::ui::palette;
use crate::ui::widgets::control::{refresh_button, ControlExt};
use crate::ui::widgets::pill::semantic_badge;
use crate::ui::ProxyFilterApp;
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::theme::ActiveTheme;
use gpui_kit::component::{h_flex, v_flex, Disableable, IconName};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

/// Read-only socket lookup. Expands to fill the viewport when `tables_fill()`
/// is true, or falls back to a fixed table height on compact/short windows.
pub(in crate::ui) fn render(app: &ProxyFilterApp, cx: &mut Context<ProxyFilterApp>) -> Div {
    let rows = app.port_lookup.visible_rows(cx);
    v_flex()
        .w_full()
        .min_w_0()
        .when(app.tables_fill(), |v| v.flex_1().min_h_0())
        .gap_2p5()
        .child(toolbar(app, rows.is_empty(), cx))
        .child(table::section(rows, app, cx))
}

fn toolbar(app: &ProxyFilterApp, empty: bool, cx: &Context<ProxyFilterApp>) -> Div {
    let lookup = &app.port_lookup;
    let theme = cx.theme();
    let auto_frozen = lookup.auto_frozen(app.desk.hold_order);
    let refresh = refresh_button(
        "port-refresh-spin",
        Button::new("port-refresh")
            .icon(AssetIcon::RefreshCw)
            .disabled(lookup.loading() || lookup.frozen)
            .text_label(if lookup.loading() {
                tr::waiting()
            } else {
                tr::refresh_now()
            }),
        cx.listener(|this, _, _, cx| this.request_port_lookup_refresh(cx)),
        AssetIcon::RefreshCw,
        lookup.loading(),
        cx,
    );
    let freeze = Button::new("port-freeze")
        .icon(if lookup.frozen {
            AssetIcon::Play
        } else {
            AssetIcon::Pause
        })
        .text_label(if lookup.frozen {
            tr::freeze_off()
        } else {
            tr::freeze_on()
        })
        .when(lookup.frozen, |b| b.primary())
        .when(!lookup.frozen && auto_frozen, |b| {
            b.border_color(theme.ring)
                .bg(palette::status_tint(theme.primary, theme.is_dark()))
                .text_color(theme.primary)
                .tooltip(tr::auto_frozen())
        })
        .on_click(cx.listener(|this, _, _, cx| {
            this.port_lookup.frozen = !this.port_lookup.frozen;
            cx.notify();
        }));
    let auto = refresh_button(
        "port-auto-spin",
        Button::new("port-auto-refresh")
            .icon(AssetIcon::RefreshCw)
            .text_label(tr::auto_refresh())
            .when(lookup.auto_refresh, |b| b.primary()),
        cx.listener(|this, _, _, cx| {
            this.port_lookup.auto_refresh = !this.port_lookup.auto_refresh;
            cx.notify();
        }),
        AssetIcon::RefreshCw,
        lookup.loading() && lookup.auto_refresh,
        cx,
    );
    let (filter_toggle, filter_clear) = filters::actions(app, cx);
    let mut status = h_flex()
        .flex_wrap()
        .items_center()
        .gap_1p5()
        .child(refresh)
        .child(freeze)
        .child(auto)
        .child(filter_toggle)
        .child(filter_clear)
        .child(filters::selection(app, cx))
        .child(
            Button::new("port-copy-selected")
                .icon(IconName::Copy)
                .text_label(tr::copy_selected())
                .disabled(lookup.selected.borrow().is_empty())
                .on_click(cx.listener(|this, _, _, cx| this.copy_selected_ports(cx))),
        )
        .child(
            Button::new("port-copy-all")
                .icon(IconName::Copy)
                .text_label(tr::copy_all())
                .disabled(empty)
                .on_click(cx.listener(|this, _, _, cx| this.copy_all_ports(cx))),
        );
    if lookup.frozen {
        status = status.child(semantic_badge(tr::frozen(), theme.warning, cx));
    }
    if lookup.snapshot.as_ref().is_some_and(|t| t.truncated) {
        status = status.child(semantic_badge(tr::truncated(), theme.warning, cx));
    }
    if let Some(count) = lookup
        .snapshot
        .as_ref()
        .map(|t| t.unknown_owners)
        .filter(|n| *n > 0)
    {
        status = status.child(semantic_badge(
            tr::unknown_owners(count),
            theme.muted_foreground,
            cx,
        ));
    }
    card(cx)
        .flex_shrink_0()
        .gap_2()
        .child(section_header(tr::title(), tr::subtitle(), None, cx))
        .child(status)
        .when_some(filters::advanced(app, cx), |panel, adv| panel.child(adv))
        .child(hint(tr::port_hint(), cx))
        .when(lookup.auto_refresh, |panel| {
            panel.child(hint(tr::refresh_hint(2), cx))
        })
        .when_some(lookup.error, |card, err| card.child(hint(err.label(), cx)))
}

impl ProxyFilterApp {
    /// Called every second while the socket page is visible. The state owns
    /// throttling, freeze and generation checks, so off-page ticks do nothing.
    pub(in crate::ui) fn tick_port_lookup(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if self.port_lookup.tick_due(self.desk.hold_order) {
            ProxyFilterApp::request_port_lookup_refresh(self, cx);
        }
    }

    /// Pull one read from a caller-owned tick; results are generation-guarded
    /// and a frozen snapshot stays readable.
    pub(crate) fn request_port_lookup_refresh(&mut self, cx: &mut Context<Self>) {
        let Some(request) = self.port_lookup.begin_read() else {
            return;
        };
        cx.notify();
        #[cfg(target_arch = "wasm32")]
        {
            cx.spawn(async move |this, cx| {
                let result = proxyfilter_engine::list_system_connections_async()
                    .await
                    .map_err(|_| super::ReadError::Unavailable);
                let _ = this.update(cx, |app, cx| {
                    let hold_order = app.desk.hold_order;
                    let accepted = result.is_ok()
                        && !app.port_lookup.effective_frozen(hold_order)
                        && app.port_lookup.worker == Some(request);
                    app.port_lookup.finish(request, result, hold_order);
                    if accepted {
                        app.load_port_icons(cx);
                    }
                    cx.notify();
                });
            })
            .detach();
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let task = cx.background_executor().spawn(async {
                proxyfilter_engine::list_system_connections()
                    .map_err(|_| super::ReadError::Unavailable)
            });
            cx.spawn(async move |this, cx| {
                let result = task.await;
                let _ = this.update(cx, |app, cx| {
                    let hold_order = app.desk.hold_order;
                    let accepted = result.is_ok()
                        && !app.port_lookup.effective_frozen(hold_order)
                        && app.port_lookup.worker == Some(request);
                    app.port_lookup.finish(request, result, hold_order);
                    if accepted {
                        app.load_port_icons(cx);
                    }
                    cx.notify();
                });
            })
            .detach();
        }
    }

    /// Resolve distinct known owners off the render thread. Kernel rows hold
    /// basenames only, so reuse the running-app path index and never guess a PID.
    fn load_port_icons(&mut self, cx: &mut Context<Self>) {
        let lookup = &mut self.port_lookup;
        let Some(table) = &lookup.snapshot else {
            return;
        };
        if lookup.icon_task.is_some() {
            return;
        }
        let names: std::collections::HashSet<_> = table
            .items
            .iter()
            .filter(|item| proxyfilter_engine::connections::lookup::owner_known(item))
            .map(|item| item.process.as_str())
            .collect();
        lookup.icons.retain(|name, _| names.contains(name.as_str()));
        let mut missing = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for item in &table.items {
            if lookup.icons.len() + missing.len() >= 256 {
                break;
            }
            let name = item.process.as_str();
            if names.contains(name) && !lookup.icons.contains_key(name) && seen.insert(name) {
                missing.push(name.to_owned());
            }
        }
        if missing.is_empty() {
            return;
        }
        let task = cx.background_executor().spawn(async move {
            missing
                .into_iter()
                .map(|name| {
                    let image = app_icons::resolve("", &name);
                    (name, image)
                })
                .collect::<Vec<_>>()
        });
        lookup.icon_task = Some(cx.spawn(async move |weak, cx| {
            let images = task.await;
            let _ = weak.update(cx, |app, cx| {
                app.port_lookup.icon_task = None;
                app.port_lookup.icons.extend(images);
                app.load_port_icons(cx);
                cx.notify();
            });
        }));
    }

    pub(crate) fn copy_selected_ports(&mut self, cx: &mut Context<Self>) {
        let rows = self.port_lookup.visible_rows(cx);
        let chosen: Vec<String> = rows
            .iter()
            .filter(|row| self.port_lookup.selected.borrow().contains(&row.id))
            .map(|row| row.copy_text())
            .collect();
        self.copy_port_lines(chosen, cx);
    }

    pub(crate) fn copy_all_ports(&mut self, cx: &mut Context<Self>) {
        let rows = self.port_lookup.visible_rows(cx);
        let chosen: Vec<String> = rows.iter().map(|row| row.copy_text()).collect();
        self.copy_port_lines(chosen, cx);
    }

    fn copy_port_lines(&mut self, lines: Vec<String>, cx: &mut Context<Self>) {
        if lines.is_empty() {
            return;
        }
        let count = lines.len();
        cx.write_to_clipboard(ClipboardItem::new_string(lines.join("\n")));
        self.message(tr::copied(count));
    }
}
