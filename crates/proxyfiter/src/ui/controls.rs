//! Shared interaction patterns for long lists and confirmations.
use super::{components::hint, Confirm, ProxyFiterApp};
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
    set: fn(&mut ProxyFiterApp, usize),
    cx: &Context<ProxyFiterApp>,
) -> Div {
    pager_sized(label, total, index, PAGE_SIZE, set, cx)
}

/// Same pager with a caller-chosen page size (the profile library uses 8).
pub(super) fn pager_sized(
    label: &'static str,
    total: usize,
    index: usize,
    page_size: usize,
    set: fn(&mut ProxyFiterApp, usize),
    cx: &Context<ProxyFiterApp>,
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
    app: &ProxyFiterApp,
    item: Confirm,
    index: usize,
    cx: &Context<ProxyFiterApp>,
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
                .on_click(cx.listener(move |this, _, _, cx| {
                    let ok = match &item {
                        Confirm::DeleteNode(id) => this.change_config(tr::node_deleted(), |cfg| {
                            cfg.proxies.retain(|n| &n.id != id)
                        }),
                        Confirm::DeleteRule(id) => this.change_config(tr::rule_deleted(), |cfg| {
                            cfg.rules.retain(|r| &r.id != id)
                        }),
                        Confirm::DeleteProfile(id) => {
                            crate::ui::views::profiles::ops::delete_profile(this, id, cx)
                        }
                        _ => false,
                    };
                    if ok {
                        match &item {
                            Confirm::DeleteNode(_) => this.node_page = 0,
                            Confirm::DeleteRule(id) => this.rule_screen.forget(id),
                            Confirm::DeleteProfile(_) => this.profile_page = 0,
                            _ => {}
                        }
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
pub(super) fn interface_toggle(app: &ProxyFiterApp, cx: &Context<ProxyFiterApp>) -> Button {
    let label = if app.interfaces.is_none() {
        tr::choose_adapter()
    } else {
        tr::hide_adapters()
    };
    Button::new("interface-picker")
        .small()
        .outline()
        .label(label)
        .on_click(cx.listener(|this, _, _, cx| {
            if this.interfaces.is_none() {
                this.refresh_interfaces();
            } else {
                this.interfaces = None;
                this.message(tr::adapter_list_hidden());
            }
            cx.notify();
        }))
}

impl ProxyFiterApp {
    /// Explicitly refresh the local adapter picker; never enumerate from render.
    pub(super) fn refresh_interfaces(&mut self) {
        self.interfaces = None;
        match proxyfiter_engine::try_list_system_interfaces() {
            Ok(list) => {
                let found = list.iter().any(|nic| nic.is_up);
                self.interfaces = Some(list);
                self.message(if found {
                    tr::refreshed()
                } else {
                    tr::none_available()
                });
            }
            Err(err) => self.problem(&err.context(Problem::new(tr::adapter_error, "PF5006"))),
        }
    }
}

impl ProxyFiterApp {
    /// The last explicit enumeration, limited to the current page or draft.
    pub(super) fn adapters(&self) -> &[proxyfiter_core::NetworkInterfaceInfo] {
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
