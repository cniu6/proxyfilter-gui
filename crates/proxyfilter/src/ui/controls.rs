//! Shared interaction patterns for long lists and confirmations.
use super::{components::hint, Confirm, ProxyFilterApp};
use crate::i18n::{common, nodes as tr};
use crate::problem::Problem;
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex, Sizable,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

pub(super) const PAGE_SIZE: usize = 12;

/// Render a bounded page so a large profile doesn't create thousands of GPUI inputs.
pub(super) fn pager(
    label: &'static str,
    total: usize,
    index: usize,
    set: fn(&mut ProxyFilterApp, usize),
    cx: &Context<ProxyFilterApp>,
) -> Div {
    pager_sized(label, total, index, PAGE_SIZE, set, cx)
}

/// Same pager with a caller-chosen page size (the profile library uses 8).
pub(super) fn pager_sized(
    label: &'static str,
    total: usize,
    index: usize,
    page_size: usize,
    set: fn(&mut ProxyFilterApp, usize),
    cx: &Context<ProxyFilterApp>,
) -> Div {
    let pages = total.div_ceil(page_size.max(1)).max(1);
    let index = index.min(pages - 1);
    h_flex()
        .items_center()
        .gap_2()
        .flex_wrap()
        .child(hint(tr::page_summary(total, index + 1, pages), cx))
        .when(index > 0, |row| {
            row.child(
                Button::new((label, 0usize))
                    .small()
                    .outline()
                    .label(common::previous())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        set(this, index - 1);
                        cx.notify();
                    })),
            )
        })
        .when(index + 1 < pages, |row| {
            row.child(
                Button::new((label, 1usize))
                    .small()
                    .outline()
                    .label(common::next())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        set(this, index + 1);
                        cx.notify();
                    })),
            )
        })
}

/// A second, distinct button prevents a repeated click deleting another row.
pub(super) fn deletion(
    app: &ProxyFilterApp,
    item: Confirm,
    index: usize,
    cx: &Context<ProxyFilterApp>,
) -> Div {
    if app.confirm.as_ref() != Some(&item) {
        return h_flex().child(
            Button::new(("request-delete", index))
                .small()
                .ghost()
                .label(common::delete())
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.confirm = Some(item.clone());
                    cx.notify();
                })),
        );
    }
    h_flex()
        .gap_1()
        .child(
            Button::new("delete-confirm")
                .small()
                .danger()
                .label(tr::confirm_delete())
                .on_click(cx.listener(move |this, _, window, cx| {
                    match &item {
                        Confirm::DeleteNode(id) => {
                            let id = id.clone();
                            this.change_config(
                                tr::node_deleted(),
                                window,
                                cx,
                                move |cfg| cfg.proxies.retain(|n| n.id != id),
                                |app, ok, _, _| {
                                    if ok {
                                        app.node_page = 0;
                                    }
                                },
                            );
                        }
                        Confirm::DeleteGroup(id) => {
                            let id = id.clone();
                            this.change_config(
                                tr::group_deleted(),
                                window,
                                cx,
                                move |cfg| cfg.proxy_groups.retain(|g| g.id != id),
                                |_, _, _, _| {},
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
                                move |app, ok, _, _| {
                                    if ok {
                                        app.rule_screen.forget(&rid);
                                    }
                                },
                            );
                        }
                        Confirm::DeleteProfile(id) => {
                            crate::ui::views::profiles::ops::delete_profile(this, id, window, cx);
                        }
                        _ => {}
                    }
                    cx.notify();
                })),
        )
        .child(
            Button::new("delete-cancel")
                .small()
                .outline()
                .label(common::cancel())
                .on_click(cx.listener(|this, _, _, cx| {
                    this.confirm = None;
                    cx.notify();
                })),
        )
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
        .small()
        .outline()
        .label(label)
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
    /// Explicitly refresh the local adapter picker off the UI thread; never enumerate from render.
    pub(super) fn refresh_interfaces(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.interfaces_pending {
            return;
        }
        self.interfaces = None;
        self.interfaces_pending = true;
        self.interfaces_epoch = self.interfaces_epoch.wrapping_add(1);
        let epoch = self.interfaces_epoch;
        let task = cx
            .background_executor()
            .spawn(async { proxyfilter_engine::try_list_system_interfaces() });
        cx.spawn_in(window, async move |weak, cx| {
            let result = task.await;
            let _ = weak.update_in(cx, |app, _window, cx| {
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
        match list.iter().find(|nic| nic.id == id && nic.is_up) {
            Some(nic) => tr::bound_visible(&nic.friendly_name, clear_label),
            None => tr::bound_missing(clear_label),
        }
    }
}
