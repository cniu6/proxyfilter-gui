//! Shared interaction patterns for long lists and confirmations.
use super::widgets::dense_table::icon_action;
use super::{Confirm, ProxyFilterApp};
use crate::i18n::{common, nodes as tr};
use crate::problem::Problem;
use crate::ui::widgets::control::ControlExt;
use crate::ui::widgets::egress_picker::nic_set_name;
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::{button::Button, h_flex};
use gpui_kit::*;
use proxyfilter_core::nic_members;

/// Dense table delete trigger: opens the centered confirmation modal rather
/// than cramming inline red confirm buttons into a 30 px row.
pub(super) fn deletion_icon(
    name: &str,
    item: Confirm,
    key: impl Into<SharedString>,
    cx: &Context<ProxyFilterApp>,
) -> Div {
    let key: SharedString = key.into();
    h_flex().child(
        icon_action(
            format!("ask-delete-{key}"),
            AssetIcon::Trash,
            common::delete(),
        )
        .accessibility_label(format!("{} · {name}", common::delete()))
        .on_click(cx.listener(move |this, _, _, cx| {
            this.confirm = Some(item.clone());
            cx.notify();
        })),
    )
}

pub(super) fn perform_delete(
    this: &mut ProxyFilterApp,
    item: &Confirm,
    window: &mut Window,
    cx: &mut Context<ProxyFilterApp>,
) {
    match item {
        Confirm::DeleteNode(id) => {
            let id = id.clone();
            this.change_config(
                tr::node_deleted(),
                window,
                cx,
                move |cfg| cfg.proxies.retain(|n| n.id != id),
                |_, _, _| {},
            );
        }
        Confirm::DeleteGroup(id) => {
            let id = id.clone();
            this.change_config(
                tr::group_deleted(),
                window,
                cx,
                move |cfg| cfg.proxy_groups.retain(|g| g.id != id),
                |_, _, _| {},
            );
        }
        Confirm::DeleteChain(id) => {
            let id = id.clone();
            this.change_config(
                crate::i18n::chains::deleted(),
                window,
                cx,
                move |cfg| cfg.proxy_chains.retain(|c| c.id != id),
                |_, _, _| {},
            );
        }
        Confirm::DeleteRule(id) => {
            let id = id.clone();
            let rid = id.clone();
            this.change_config(
                tr::rule_deleted(),
                window,
                cx,
                move |cfg| cfg.rules.retain(|r| r.id != id),
                move |app, ok, _| {
                    if ok {
                        app.rule_screen.forget(&rid);
                    }
                },
            );
        }
        Confirm::DeleteProfile(id) => {
            let clear_target = matches!(
                this.profile_modal.as_ref().map(|m| &m.target),
                Some(crate::ui::views::profiles::modal::ModalTarget::SavedProfile { id: cur, .. })
                    if cur == id
            );
            crate::ui::views::profiles::ops::delete_profile(this, id, window, cx);
            if clear_target {
                if let Ok(raw) = this.core.read_profile_toml(None) {
                    if let Some(m) = &mut this.profile_modal {
                        m.load_text(
                            crate::ui::views::profiles::modal::ModalTarget::LiveRouting,
                            raw,
                            window,
                            cx,
                        );
                    }
                }
            }
        }
        Confirm::DeleteStartupScript(id) => {
            this.delete_startup_script(id.clone(), cx);
        }
        _ => {}
    }
}

/// Reveal local adapter metadata only at the user's request. Closing a picker
/// never clears the interface ID selected in a draft.
pub(super) fn interface_toggle(app: &ProxyFilterApp, cx: &Context<ProxyFilterApp>) -> Button {
    let label = if app.interfaces.is_none() {
        tr::choose_adapter()
    } else {
        tr::hide_adapters()
    };
    Button::new("interface-picker")
        .icon(AssetIcon::EthernetPort)
        .text_label(label)
        .on_click(cx.listener(|this, _, window, cx| {
            if this.interfaces.is_none() {
                this.refresh_interfaces(window, cx);
            } else {
                this.interfaces = None;
                this.interfaces_pending = false;
                this.interfaces_epoch = this.interfaces_epoch.wrapping_add(1);
                this.message(tr::adapter_list_hidden());
            }
            cx.notify();
        }))
}

impl ProxyFilterApp {
    /// Silently populate `self.interfaces` once when entering Rules/Proxies
    /// or opening an inline action picker so NIC names stay readable without
    /// flashing a toast or clearing already-loaded data.
    pub(super) fn ensure_interfaces_loaded(&mut self, cx: &mut Context<Self>) {
        if self.interfaces.is_some() || self.interfaces_pending {
            return;
        }
        self.interfaces_pending = true;
        self.interfaces_epoch = self.interfaces_epoch.wrapping_add(1);
        let epoch = self.interfaces_epoch;
        #[cfg(target_arch = "wasm32")]
        {
            cx.spawn(async move |weak, cx| {
                let result = proxyfilter_engine::try_list_system_interfaces_async().await;
                let _ = weak.update(cx, |app, cx| {
                    if app.interfaces_epoch != epoch {
                        return;
                    }
                    app.interfaces_pending = false;
                    if let Ok(list) = result {
                        app.interfaces = Some(list);
                        cx.notify();
                    }
                });
            })
            .detach();
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let task = cx
                .background_executor()
                .spawn(async { proxyfilter_engine::try_list_system_interfaces() });
            cx.spawn(async move |weak, cx| {
                let result = task.await;
                let _ = weak.update(cx, |app, cx| {
                    if app.interfaces_epoch != epoch {
                        return;
                    }
                    app.interfaces_pending = false;
                    if let Ok(list) = result {
                        app.interfaces = Some(list);
                        cx.notify();
                    }
                });
            })
            .detach();
        }
    }

    /// Explicitly refresh the local adapter picker off the UI thread; never enumerate from render.
    pub(super) fn refresh_interfaces(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if self.interfaces_pending {
            return;
        }
        self.interfaces = None;
        self.interfaces_pending = true;
        self.interfaces_epoch = self.interfaces_epoch.wrapping_add(1);
        let epoch = self.interfaces_epoch;
        #[cfg(target_arch = "wasm32")]
        {
            cx.spawn(async move |weak, cx| {
                let result = proxyfilter_engine::try_list_system_interfaces_async().await;
                let _ = weak.update(cx, |app, cx| {
                    if app.interfaces_epoch != epoch {
                        return;
                    }
                    app.interfaces_pending = false;
                    match result {
                        Ok(list) => {
                            let found = list.iter().any(|nic| nic.is_up);
                            app.interfaces = Some(list);
                            app.message(if found {
                                tr::refreshed()
                            } else {
                                tr::none_available()
                            });
                        }
                        Err(err) => {
                            app.problem(&err.context(Problem::new(tr::adapter_error, "PF5006")))
                        }
                    }
                    cx.notify();
                });
            })
            .detach();
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let task = cx
                .background_executor()
                .spawn(async { proxyfilter_engine::try_list_system_interfaces() });
            cx.spawn(async move |weak, cx| {
                let result = task.await;
                let _ = weak.update(cx, |app, cx| {
                    if app.interfaces_epoch != epoch {
                        return;
                    }
                    app.interfaces_pending = false;
                    match result {
                        Ok(list) => {
                            let found = list.iter().any(|nic| nic.is_up);
                            app.interfaces = Some(list);
                            app.message(if found {
                                tr::refreshed()
                            } else {
                                tr::none_available()
                            });
                        }
                        Err(err) => {
                            app.problem(&err.context(Problem::new(tr::adapter_error, "PF5006")))
                        }
                    }
                    cx.notify();
                });
            })
            .detach();
        }
    }
}

impl ProxyFilterApp {
    /// The last explicit enumeration, limited to the current page or draft.
    pub(super) fn adapters(&self) -> &[proxyfilter_core::NetworkInterfaceInfo] {
        self.interfaces.as_deref().unwrap_or_default()
    }

    /// A collapsed picker is intentionally different from a failed lookup.
    pub(super) fn interface_label(&self, id: &str, clear_label: &str) -> String {
        let Some(list) = &self.interfaces else {
            return tr::bound_hidden(clear_label);
        };
        let up = |id: &str| list.iter().find(|nic| nic.id == id && nic.is_up);
        // A set is bound while any of its adapters is up.
        if !nic_members(id).into_iter().any(|id| up(id).is_some()) {
            return tr::bound_missing(clear_label);
        }
        let name = nic_set_name(id, |id| up(id).map(|nic| nic.friendly_name.clone()));
        tr::bound_visible(name.unwrap_or_default(), clear_label)
    }
}
