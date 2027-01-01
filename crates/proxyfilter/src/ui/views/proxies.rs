//! Upstream proxy nodes and logical proxy groups: one line of tools and one
//! dense, virtual table (`table.rs`) shaped by `rows.rs`. Node and group
//! editors replace the table while open.
pub(super) mod batch;
mod chain_editor;
pub(super) mod confirm;
mod editor;
mod egress;
pub(in crate::ui) mod group_editor;
mod latency;
mod node_dns;
mod rows;
mod table;

pub(in crate::ui) use batch::BatchState;
pub(in crate::ui) use rows::describe_udp_probe;

use crate::i18n::nodes as tr;
use crate::ui::views::{batch_io, ports};
use crate::ui::widgets::control::{self, ControlExt};
use crate::ui::widgets::motion::enter;
use crate::ui::{
    chain_draft::ChainDraft,
    node_draft::{GroupDraft, NodeDraft},
    NavTab, ProxyFilterApp, ProxyKindFilter,
};
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex, v_flex, Disableable, IconName,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

/// Scroll the node table to `id`.
pub(in crate::ui) fn reveal(app: &ProxyFilterApp, id: &str) {
    table::reveal(app, id);
}

pub(crate) fn render(app: &ProxyFilterApp, cx: &mut Context<ProxyFilterApp>) -> Div {
    if let Some(draft) = &app.node {
        return editor::render(app, draft, cx);
    }
    if let Some(draft) = &app.group {
        return group_editor::render(app, draft, cx);
    }
    if let Some(draft) = &app.chain {
        return chain_editor::render(app, draft, cx);
    }

    if let Some(confirmation) = confirm::banner(app, cx) {
        return v_flex().w_full().gap_2().child(confirmation);
    }
    let rows = table::visible(app);
    let stale = app.node_batch.revision_mismatch(app.core.config_revision());
    let selected = if stale { 0 } else { app.node_batch.len() };
    let has_nodes = !app.core.config.read().proxies.is_empty();
    let small = app.small_toolbar();
    let header_actions = h_flex()
        .items_center()
        .gap_2()
        .flex_wrap()
        .child(
            Button::new("import-proxies")
                .icon(AssetIcon::Download)
                .label_or_icon(small, crate::i18n::batch_io::import_button())
                .on_click(cx.listener(|this, _, window, cx| {
                    batch_io::open(this, batch_io::BatchIoKind::Proxies, window, cx);
                })),
        )
        .child(export_picker(small, cx))
        .child(
            Button::new("probe-all-nodes")
                .icon(AssetIcon::Activity)
                .tooltip(tr::upstream_hint())
                .label_or_icon(small, tr::probe_all())
                .disabled(!has_nodes)
                .on_click(cx.listener(|this, _, _, cx| {
                    match this.core.probe_all_nodes(&[]) {
                        Ok(n) => this.message(tr::probe_all_started(n)),
                        Err(err) => this.problem(&err),
                    }
                    let _ = this.core.probe_nodes_udp(&[]);
                    cx.notify();
                })),
        )
        .child(
            Button::new("latency-url")
                .icon(AssetIcon::Globe)
                .label_or_icon(small, tr::latency_url())
                .tooltip(tr::latency_url_hint())
                .on_click(cx.listener(|this, _, window, cx| {
                    latency::toggle(this, window, cx);
                    cx.notify();
                })),
        )
        .child(
            Button::new("new-proxy-group")
                .icon(AssetIcon::Layers)
                .label_or_icon(small, tr::add_group())
                .on_click(cx.listener(|this, _, window, cx| {
                    this.proxies_hovered = false;
                    this.proxies_frozen_bytes = None;
                    this.interfaces = None;
                    this.group = Some(GroupDraft::new(None, window, cx));
                    this.confirm = None;
                    cx.notify();
                })),
        )
        .child(
            Button::new("new-proxy-chain")
                .icon(AssetIcon::Link)
                .label_or_icon(small, crate::i18n::chains::add_chain())
                .on_click(cx.listener(|this, _, window, cx| {
                    this.proxies_hovered = false;
                    this.proxies_frozen_bytes = None;
                    this.interfaces = None;
                    this.chain = Some(ChainDraft::new(None, window, cx));
                    this.confirm = None;
                    cx.notify();
                })),
        )
        .child(
            Button::new("new-node")
                .primary()
                .icon(IconName::Plus)
                .text_label(tr::add_node())
                .on_click(cx.listener(|this, _, window, cx| {
                    this.proxies_hovered = false;
                    this.proxies_frozen_bytes = None;
                    this.interfaces = None;
                    this.node = Some(NodeDraft::new(None, window, cx));
                    this.confirm = None;
                    cx.notify();
                })),
        );

    let bar = h_flex()
        .flex_shrink_0()
        .items_center()
        .justify_between()
        .gap_2()
        .flex_wrap()
        .child(crate::ui::widgets::segmented::segmented(
            "proxy-kind-filter",
            &[
                (ProxyKindFilter::All, tr::filter_all()),
                (ProxyKindFilter::Groups, tr::filter_groups()),
                (
                    ProxyKindFilter::Chains,
                    crate::i18n::chains::filter_chains(),
                ),
                (ProxyKindFilter::Nodes, tr::filter_nodes()),
            ],
            app.proxy_filter,
            |this, f, _, _| {
                this.proxy_filter = f;
                this.node_batch.retain_visible(&this.visible_ids());
                this.proxy_scroll.scroll_to_item(0, ScrollStrategy::Top);
                this.confirm = None;
            },
            cx,
        ))
        .child(header_actions);

    v_flex()
        .flex_1()
        .min_h_0()
        .gap_2p5()
        .child(bar)
        .when_some(app.latency_url.as_ref(), |page, field| {
            page.child(latency::strip(field, cx))
        })
        .child(enter(
            "proxy-list",
            app.proxy_filter as u64,
            v_flex()
                .w_full()
                .min_h_0()
                .when(app.tables_fill(), |list| list.flex_1())
                .child(table::render(app, rows, cx)),
        ))
        // Below the list, so the first tick moves no row under the pointer.
        .when(selected > 0, |page| {
            page.child(batch_toolbar(app, selected, cx))
        })
}

/// Export the ticked rows, or everything, to the clipboard or a file.
fn export_picker(small: bool, cx: &mut Context<ProxyFilterApp>) -> impl IntoElement {
    let entity = cx.entity().downgrade();
    let trigger = if small {
        // The caret does not fit beside a lone icon.
        Button::new("export-proxies")
    } else {
        control::picker("export-proxies")
    };
    trigger
        .icon(AssetIcon::FileDown)
        .label_or_icon(small, crate::i18n::batch_io::export_button())
        .picker_menu(move |menu, _, _| {
            let (copy, save) = (entity.clone(), entity.clone());
            menu.item(
                control::menu_item_icon(AssetIcon::Copy, crate::i18n::batch_io::copy_export())
                    .on_click(move |_, _, cx| {
                        let _ = copy.update(cx, |this, cx| {
                            batch_io::request_copy(this, batch_io::BatchIoKind::Proxies, cx);
                        });
                    }),
            )
            .item(
                control::menu_item_icon(AssetIcon::FileDown, crate::i18n::profiles::save_file())
                    .on_click(move |_, window, cx| {
                        let _ = save.update(cx, |this, cx| {
                            batch_io::request_save(
                                this,
                                batch_io::BatchIoKind::Proxies,
                                window,
                                cx,
                            );
                        });
                    }),
            )
        })
}

fn batch_toolbar(app: &ProxyFilterApp, selected: usize, cx: &mut Context<ProxyFilterApp>) -> Div {
    let revision = app.core.config_revision();
    let visible = app.visible_ids();
    let all_selected =
        !visible.is_empty() && visible.iter().all(|id| app.node_batch.is_selected(id));
    let bar = crate::ui::components::selection_strip(cx)
        .gap_2()
        .flex_wrap()
        .child(
            Button::new("proxy-select-all")
                .text_label(if all_selected {
                    crate::i18n::common::deselect_all()
                } else {
                    tr::select_all_visible()
                })
                .disabled(visible.is_empty())
                .on_click(cx.listener(move |this, _, _, cx| {
                    let ids = this.visible_ids();
                    if !ids.is_empty() && ids.iter().all(|id| this.node_batch.is_selected(id)) {
                        this.node_batch.clear_visible(&ids);
                    } else {
                        let rev = this.core.config_revision();
                        this.node_batch.sync_revision(rev);
                        this.node_batch.select_visible(&ids, rev);
                    }
                    cx.notify();
                })),
        )
        .child(
            Button::new("proxy-clear-selection")
                .text_label(tr::clear_selection())
                .on_click(cx.listener(|this, _, _, cx| {
                    let ids = this.visible_ids();
                    this.node_batch.clear_visible(&ids);
                    cx.notify();
                })),
        )
        .child(
            div()
                .text_size(crate::ui::tokens::BODY)
                .child(tr::selected_count(selected)),
        );
    bar.child(
        Button::new("proxy-move-top")
            .text_label(tr::batch_move_top())
            .tooltip(tr::priority_hint())
            .on_click(cx.listener(move |this, _, window, cx| {
                this.run_batch_move(batch::Move::Top, revision, window, cx);
            })),
    )
    .child(
        Button::new("proxy-move-bottom")
            .text_label(tr::batch_move_bottom())
            .on_click(cx.listener(move |this, _, window, cx| {
                this.run_batch_move(batch::Move::Bottom, revision, window, cx);
            })),
    )
    .child(group_picker(app, selected, cx))
    .child(
        Button::new("proxy-copy-selected")
            .icon(IconName::Copy)
            .text_label(crate::i18n::batch_io::copy_selected())
            .on_click(cx.listener(|this, _, _, cx| {
                crate::ui::views::batch_io::request_copy(
                    this,
                    crate::ui::views::batch_io::BatchIoKind::Proxies,
                    cx,
                );
            })),
    )
    .child(control::refresh_button(
        "proxy-refresh-ips-spin",
        Button::new("proxy-refresh-ips")
            .icon(AssetIcon::RefreshCw)
            .text_label(tr::refresh_ips_all())
            .tooltip(tr::exit_ip_hint()),
        cx.listener(move |this, _, window, cx| {
            this.run_batch_ip_refresh(revision, window, cx);
        }),
        AssetIcon::RefreshCw,
        app.node_batch
            .selected_ids()
            .iter()
            .any(|id| app.core.node_ips(id).running),
        cx,
    ))
    .child(
        Button::new("proxy-batch-delete")
            .danger()
            .icon(AssetIcon::Trash)
            .text_label(tr::batch_delete())
            .on_click(cx.listener(move |this, _, _, cx| {
                this.request_batch_delete(revision, cx);
            })),
    )
}

fn group_picker(app: &ProxyFilterApp, selected: usize, cx: &mut Context<ProxyFilterApp>) -> Div {
    let groups: Vec<(String, String)> = {
        let cfg = app.core.config.read();
        cfg.proxy_groups
            .iter()
            .map(|group| (group.id.clone(), group.name.clone()))
            .collect()
    };
    let disabled = selected == 0 || groups.is_empty();
    let revision = app.core.config_revision();
    let entity = cx.entity().downgrade();
    control::picker("proxy-add-to-group")
        .text_label(tr::add_to_group())
        .tooltip(format!(
            "{} · {}",
            tr::choose_group(),
            tr::drag_to_group_hint()
        ))
        .disabled(disabled)
        .picker_menu(move |menu, _, _| {
            let mut menu = menu;
            for (id, name) in groups.clone() {
                let group_id = id.clone();
                let entity = entity.clone();
                menu = menu.item(control::menu_item(name).on_click(move |_, window, cx| {
                    let _ = entity.update(cx, |this, cx| {
                        if revision == this.core.config_revision() {
                            this.run_add_to_group(&group_id, window, cx);
                        }
                    });
                }));
            }
            menu
        })
}

/// The table's name in the preferences file.
pub(in crate::ui) const TABLE: &str = table::KEY;

impl ProxyFilterApp {
    /// Ids currently shown by the filter, in table order.
    pub(in crate::ui) fn visible_ids(&self) -> Vec<String> {
        table::visible(self).into_iter().map(|row| row.id).collect()
    }

    fn selected_ids_for_action(&mut self, revision: u64) -> Option<Vec<String>> {
        if revision != self.core.config_revision() || self.node_batch.sync_revision(revision) {
            self.message(tr::selection_stale());
            return None;
        }
        if self.node_batch.is_empty() {
            return None;
        }
        Some(self.node_batch.selected_ids())
    }

    fn run_batch_move(
        &mut self,
        how: batch::Move,
        revision: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(ids) = self.selected_ids_for_action(revision) else {
            return;
        };
        self.run_move_for(&ids, how, window, cx);
    }

    /// Reorder one row or an explicit id set without changing the selection.
    /// Drag-and-drop reorder inside one kind's list. A selected row carries
    /// the rest of its selected same-kind rows with it, like the ports list.
    pub(in crate::ui) fn run_move_to(
        &mut self,
        dragged: &str,
        target: &str,
        top: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let revision = self.core.config_revision();
        self.node_batch.sync_revision(revision);
        let frame = self.frame();
        if !self.allows(frame) {
            return;
        }
        let selected = if self.node_batch.is_selected(dragged) {
            self.node_batch.selected_ids()
        } else {
            Vec::new()
        };
        let mut candidate = self.core.config.read().clone();
        if !batch::apply_move_to(&mut candidate, dragged, target, top, &selected) {
            return;
        }
        self.apply_async(
            frame,
            candidate,
            tr::batch_applied(),
            window,
            cx,
            move |app, ok, _| {
                if ok && app.node_batch.pinned_revision() == Some(revision) {
                    app.node_batch.repin_revision(app.core.config_revision());
                }
            },
        );
    }

    pub(in crate::ui) fn run_reorder_member(
        &mut self,
        group_id: &str,
        from_id: &str,
        to_id: &str,
        top: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let revision = self.core.config_revision();
        let frame = self.frame();
        if !self.allows(frame) {
            return;
        }
        let mut candidate = self.core.config.read().clone();
        let selected = self.node_batch.selected_ids();
        if !batch::apply_reorder_member(&mut candidate, group_id, from_id, to_id, top, &selected) {
            return;
        }
        self.apply_async(
            frame,
            candidate,
            tr::batch_applied(),
            window,
            cx,
            move |app, ok, _| {
                if ok && app.node_batch.pinned_revision() == Some(revision) {
                    app.node_batch.repin_revision(app.core.config_revision());
                }
            },
        );
    }

    pub(in crate::ui) fn run_move_for(
        &mut self,
        ids: &[String],
        how: batch::Move,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let revision = self.core.config_revision();
        self.node_batch.sync_revision(revision);
        let frame = self.frame();
        if !self.allows(frame) {
            return;
        }
        let mut candidate = self.core.config.read().clone();
        let moved = batch::apply_move(&mut candidate, ids, how);
        if moved == 0 {
            self.message(tr::batch_moved(0));
            cx.notify();
            return;
        }
        self.apply_async(
            frame,
            candidate,
            tr::batch_applied(),
            window,
            cx,
            move |app, ok, _| {
                if ok && app.node_batch.pinned_revision() == Some(revision) {
                    app.node_batch.repin_revision(app.core.config_revision());
                }
            },
        );
    }

    /// Add draggable rows to a group. The same helper serves the toolbar's
    /// group picker, so drag is never the only way to perform the action.
    pub(in crate::ui) fn add_ids_to_group(
        &mut self,
        ids: &[String],
        group_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let revision = self.core.config_revision();
        self.node_batch.sync_revision(revision);
        let frame = self.frame();
        if !self.allows(frame) {
            return;
        }
        let mut candidate = self.core.config.read().clone();
        let added = batch::apply_add_to_group(&mut candidate, ids, group_id);
        if added == 0 {
            self.message(tr::add_to_group_done(0));
            cx.notify();
            return;
        }
        self.apply_async(
            frame,
            candidate,
            tr::group_members_added(),
            window,
            cx,
            move |app, ok, _| {
                if ok && app.node_batch.pinned_revision() == Some(revision) {
                    app.node_batch.repin_revision(app.core.config_revision());
                }
            },
        );
    }

    fn run_add_to_group(&mut self, group_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ids) = self.selected_ids_for_action(self.core.config_revision()) else {
            return;
        };
        self.add_ids_to_group(&ids, group_id, window, cx);
    }

    fn run_batch_ip_refresh(
        &mut self,
        revision: u64,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(ids) = self.selected_ids_for_action(revision) else {
            return;
        };
        self.refresh_exits_for(&ids, cx);
    }

    fn refresh_servers_for(&mut self, ids: &[String], cx: &mut Context<Self>) {
        let node_ids = batch::expand_probe_targets(&self.core.config.read(), ids);
        if node_ids.is_empty() {
            self.message(tr::no_nodes());
        } else {
            if let Err(err) = self.core.relocate_servers(&node_ids) {
                self.problem(&err);
            }
            match self.core.probe_all_nodes(&node_ids) {
                Ok(count) => self.message(tr::probe_all_started(count)),
                Err(err) => self.problem(&err),
            }
            let _ = self.core.probe_nodes_udp(&node_ids);
        }
        cx.notify();
    }

    fn refresh_exits_for(&mut self, ids: &[String], cx: &mut Context<Self>) {
        let node_ids = batch::expand_probe_targets(&self.core.config.read(), ids);
        if node_ids.is_empty() {
            self.message(tr::ip_refresh_failed());
        } else {
            match self.core.refresh_node_ips(&node_ids) {
                Ok(count) => self.message(tr::ip_refresh_started(count)),
                Err(err) => self.problem(&err),
            }
        }
        cx.notify();
    }

    /// Go to what still uses an entry, from the notice that refused to delete it.
    pub(in crate::ui) fn open_reference(
        &mut self,
        to: &batch::DeleteBlocker,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use batch::DeleteBlocker;
        self.confirm = None;
        self.node_batch.cancel_delete();
        match to {
            DeleteBlocker::Rule(id, _) => {
                let rule = self
                    .core
                    .config
                    .read()
                    .rules
                    .iter()
                    .find(|r| &r.id == id)
                    .cloned();
                if let Some(rule) = rule {
                    self.edit_rule(rule, window, cx);
                }
            }
            DeleteBlocker::DefaultAction => {
                self.navigate(NavTab::Rules);
                self.edit_default_rule(window, cx);
            }
            DeleteBlocker::Group(id, _) => {
                self.navigate(NavTab::Proxies);
                table::open_editor(self, rows::Kind::Group, id, window, cx);
            }
            DeleteBlocker::Chain(id, _) => {
                self.navigate(NavTab::Proxies);
                table::open_editor(self, rows::Kind::Chain, id, window, cx);
            }
            DeleteBlocker::Port(id, _) => {
                self.navigate(NavTab::Ports);
                let (revision, cfg) = self.core.config_snapshot();
                let port = cfg.proxy_ports.iter().find(|p| &p.id == id);
                // An unsaved port form is left as it is.
                if let (Some(port), None) = (port, &self.ports.draft) {
                    let draft = ports::Draft::new(Some(port), revision, window, cx);
                    self.page_scrolls.reset(NavTab::Ports);
                    self.ports.draft = Some(draft);
                    self.ports.error = None;
                }
            }
        }
        cx.notify();
    }

    fn request_batch_delete(&mut self, revision: u64, cx: &mut Context<Self>) {
        if self.selected_ids_for_action(revision).is_none() {
            return;
        }
        self.node_batch.request_delete(revision);
        cx.notify();
    }

    pub(in crate::ui) fn confirm_batch_delete(
        &mut self,
        ids: Vec<String>,
        revision: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.core.config_revision() != revision
            || self.node_batch.sync_revision(revision)
            || self.node_batch.pending_delete() != Some(ids.as_slice())
            || self.node_batch.selected_ids() != ids
        {
            self.node_batch.cancel_delete();
            cx.notify();
            return;
        }
        let cfg = self.core.config.read().clone();
        if !batch::delete_blockers(&cfg, &ids).is_empty() {
            self.node_batch.cancel_delete();
            cx.notify();
            return;
        }
        self.node_batch.cancel_delete();
        let deleted_count = ids.len();
        // The callback reports the actual number deleted, not a reorder notice.
        self.change_config(
            "",
            window,
            cx,
            move |cfg| {
                cfg.proxies
                    .retain(|node| !ids.iter().any(|id| id == &node.id));
                cfg.proxy_groups
                    .retain(|group| !ids.iter().any(|id| id == &group.id));
                cfg.proxy_chains
                    .retain(|chain| !ids.iter().any(|id| id == &chain.id));
            },
            move |app, ok, _| {
                if ok {
                    app.node_batch.clear();
                    app.success(tr::batch_deleted(deleted_count));
                }
            },
        );
        cx.notify();
    }
}
