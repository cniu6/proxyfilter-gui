//! Compact, Argus-dense inline process snapshot table with instant search,
//! quick filter chips (All / Traffic / Active ports), single-line 28 px rows,
//! native `.exe` icons, checkbox + Shift-click multi-select, and one-click apply.
//! Embedded directly inline in the Rule Editor (`DraftApps`) and under the
//! Rules toolbar (`QuickCreate`) without blocking the page with a modal.
use crate::format::format_bps;
use crate::i18n::{common, rule_editor, rules as tr, rules::pickers as ptr};
use crate::ui::app_icons;
use crate::ui::components::hint;
use crate::ui::fields::fresh_id;
use crate::ui::rule_draft::{split_terms, PlaceChoice, RuleSeed};
use crate::ui::widgets::control::{refresh_button, search_input, ControlExt};
use crate::ui::widgets::pill::{tag_pill, TagTone};
use crate::ui::widgets::segmented::segmented;
use crate::ui::{tokens, ProxyFilterApp};
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    checkbox::Checkbox,
    h_flex,
    input::{InputEvent, InputState},
    scroll::ScrollableElement,
    theme::ActiveTheme,
    v_flex, Disableable, Icon, IconName, Sizable, StyledExt,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfilter_core::{sort_preserving_priorities, RoutingRule, RuleAction, TransportProtocol};
use proxyfilter_engine::{capture_app_snapshot, AppPortEntry, AppProcessSnapshot};
use std::collections::{BTreeSet, HashSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::ui) enum ProcModalTarget {
    /// Embedded inline under the Rules toolbar to quick-create a rule or draft.
    QuickCreate,
    /// Embedded inline inside Rule Editor section ② (Apps) to append selected apps.
    DraftApps,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(in crate::ui) enum ProcQuickFilter {
    #[default]
    All,
    Traffic,
    ActivePorts,
}

pub(in crate::ui) struct ProcModalState {
    pub target: ProcModalTarget,
    pub filter: ProcQuickFilter,
    pub loading: bool,
    pub captured_at: String,
    pub generation: u64,
    pub items: Vec<AppProcessSnapshot>,
    pub selected_keys: HashSet<String>,
    pub last_anchor_key: Option<String>,
    pub include_ports: bool,
    pub search: Entity<InputState>,
    _sub: Subscription,
}

impl ProcModalState {
    pub(in crate::ui) fn open(
        app: &mut ProxyFilterApp,
        target: ProcModalTarget,
        window: &mut Window,
        cx: &mut Context<ProxyFilterApp>,
    ) {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder(tr::search_process()));
        let sub = cx.subscribe(&search, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });
        let generation = app
            .proc_modal
            .as_ref()
            .map(|m| m.generation.wrapping_add(1))
            .unwrap_or(1);
        app.proc_modal = Some(Self {
            target,
            filter: ProcQuickFilter::All,
            loading: true,
            captured_at: String::new(),
            generation,
            items: Vec::new(),
            selected_keys: HashSet::new(),
            last_anchor_key: None,
            include_ports: false,
            search,
            _sub: sub,
        });
        capture_snapshot(app, generation, cx);
    }

    pub(in crate::ui) fn refresh_language(&self, window: &mut Window, cx: &mut App) {
        self.search.update(cx, |input, cx| {
            input.set_placeholder(tr::search_process(), window, cx);
        });
    }

    fn visible_keys(&self, cx: &App) -> Vec<String> {
        let query = self.search.read(cx).value().to_string();
        filtered_items(&self.items, &query, self.filter)
            .into_iter()
            .map(row_key)
            .collect()
    }

    fn apply_row_click(&mut self, key: &str, shift: bool, visible_keys: &[String]) {
        apply_selection_click(
            &mut self.selected_keys,
            &mut self.last_anchor_key,
            key,
            shift,
            visible_keys,
        );
    }
}

fn capture_snapshot(app: &mut ProxyFilterApp, generation: u64, cx: &mut Context<ProxyFilterApp>) {
    let telemetry_apps = app.snapshot.app_summaries.clone();
    let task = cx
        .background_executor()
        .spawn(async move { capture_app_snapshot(&telemetry_apps) });
    cx.spawn(async move |weak, cx| {
        let items = task.await;
        let captured_at = chrono::Local::now().format("%H:%M:%S").to_string();
        let _ = weak.update(cx, |app, cx| {
            if let Some(modal) = &mut app.proc_modal {
                if modal.generation == generation {
                    for item in &items {
                        app_icons::warm_name_index(&item.name, &item.path);
                    }
                    modal.items = items;
                    modal.captured_at = captured_at;
                    modal.loading = false;
                    modal.selected_keys.clear();
                    modal.last_anchor_key = None;
                    cx.notify();
                }
            }
        });
    })
    .detach();
}

fn apply_selection_click(
    selected_keys: &mut HashSet<String>,
    last_anchor_key: &mut Option<String>,
    key: &str,
    shift: bool,
    visible_keys: &[String],
) {
    if shift {
        if let Some(anchor) = last_anchor_key.as_deref() {
            if let (Some(pos_a), Some(pos_b)) = (
                visible_keys.iter().position(|k| k == anchor),
                visible_keys.iter().position(|k| k == key),
            ) {
                let (start, end) = if pos_a <= pos_b {
                    (pos_a, pos_b)
                } else {
                    (pos_b, pos_a)
                };
                for item_key in &visible_keys[start..=end] {
                    selected_keys.insert(item_key.clone());
                }
                *last_anchor_key = Some(key.to_owned());
                return;
            }
        }
    }
    if selected_keys.contains(key) {
        selected_keys.remove(key);
    } else {
        selected_keys.insert(key.to_owned());
    }
    *last_anchor_key = Some(key.to_owned());
}

fn row_key(item: &AppProcessSnapshot) -> String {
    if item.path.is_empty() {
        item.name.to_ascii_lowercase()
    } else {
        format!(
            "{}|{}",
            item.name.to_ascii_lowercase(),
            item.path.to_ascii_lowercase()
        )
    }
}

fn filtered_items<'a>(
    items: &'a [AppProcessSnapshot],
    query: &str,
    filter: ProcQuickFilter,
) -> Vec<&'a AppProcessSnapshot> {
    let q = query.trim().to_ascii_lowercase();
    items
        .iter()
        .filter(|item| match filter {
            ProcQuickFilter::All => true,
            ProcQuickFilter::Traffic => item.total_bps() > 0 || item.total_bytes() > 0,
            ProcQuickFilter::ActivePorts => !item.ports.is_empty() || item.socket_count > 0,
        })
        .filter(|item| {
            if q.is_empty() {
                return true;
            }
            item.name.to_ascii_lowercase().contains(&q)
                || item.path.to_ascii_lowercase().contains(&q)
                || item
                    .interfaces
                    .iter()
                    .any(|nic| nic.to_ascii_lowercase().contains(&q))
                || item.pids.iter().any(|pid| pid.to_string().contains(&q))
                || item
                    .ports
                    .iter()
                    .any(|port| port.port.to_string().contains(&q))
        })
        .collect()
}

fn format_ports(ports: &[AppPortEntry]) -> String {
    if ports.is_empty() {
        return "—".to_owned();
    }
    let fmt_one = |entry: &AppPortEntry| -> String {
        let proto = match entry.protocol {
            TransportProtocol::Tcp => "TCP",
            TransportProtocol::Udp => "UDP",
            TransportProtocol::Any => "ANY",
            TransportProtocol::Quic => "QUIC",
            TransportProtocol::Icmp => "ICMP",
        };
        if entry.is_listen {
            format!("{proto}:{}*", entry.port)
        } else {
            format!("{proto}:{}", entry.port)
        }
    };
    let all: Vec<String> = ports.iter().map(fmt_one).collect();
    if all.len() <= 2 {
        all.join(", ")
    } else {
        format!("{} (+{})", all[..2].join(", "), all.len() - 2)
    }
}

fn collect_selected_names_and_ports(
    items: &[AppProcessSnapshot],
    selected_keys: &HashSet<String>,
    include_ports: bool,
) -> (Vec<String>, String) {
    let mut names = Vec::new();
    let mut seen_names = HashSet::new();
    let mut remote_ports = BTreeSet::new();
    let mut any_ports = BTreeSet::new();

    for item in items {
        let key = row_key(item);
        if !selected_keys.contains(&key) {
            continue;
        }
        let lower = item.name.to_ascii_lowercase();
        if seen_names.insert(lower) {
            names.push(item.name.clone());
        }
        if include_ports {
            for entry in &item.ports {
                if !entry.is_listen {
                    remote_ports.insert(entry.port);
                }
                any_ports.insert(entry.port);
            }
        }
    }

    let chosen_ports = if remote_ports.is_empty() {
        &any_ports
    } else {
        &remote_ports
    };
    let ports_text = chosen_ports
        .iter()
        .take(20)
        .map(|port| port.to_string())
        .collect::<Vec<_>>()
        .join("; ");
    (names, ports_text)
}

fn seed_name(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [only] => only.clone(),
        [first, second] => format!("{first} / {second}"),
        [first, rest @ ..] => format!("{first} (+{})", rest.len()),
    }
}

fn default_proxy_target(app: &ProxyFilterApp) -> Option<String> {
    let cfg = app.core.config.read();
    cfg.proxy_groups
        .first()
        .map(|g| g.id.clone())
        .or_else(|| cfg.proxies.first().map(|n| n.id.clone()))
}

/// Compact inline dense process picker table embedded directly inside the Rule
/// Editor (`DraftApps`) or under the Rules toolbar (`QuickCreate`).
pub(super) fn inline_panel(
    app: &ProxyFilterApp,
    target: ProcModalTarget,
    cx: &Context<ProxyFilterApp>,
) -> Option<Div> {
    let modal = app.proc_modal.as_ref().filter(|m| m.target == target)?;
    let theme = cx.theme().clone();
    let query = modal.search.read(cx).value().to_string();
    let filtered = filtered_items(&modal.items, &query, modal.filter);
    let selected_count = modal.selected_keys.len();
    let hide_nic = app.compact || target == ProcModalTarget::DraftApps;
    let hide_pid = app.compact;
    let rate_w = if hide_nic { px(96.) } else { px(120.) };
    let ports_w = if hide_nic { px(112.) } else { px(136.) };
    let pid_w = px(58.);

    let filter_chips = segmented(
        "proc-inline-filter",
        &[
            (ProcQuickFilter::All, tr::proc_filter_all()),
            (ProcQuickFilter::Traffic, tr::proc_filter_traffic()),
            (ProcQuickFilter::ActivePorts, tr::proc_filter_active()),
        ],
        modal.filter,
        |this, next, _, _| {
            if let Some(m) = &mut this.proc_modal {
                m.filter = next;
            }
        },
        cx,
    );

    let toolbar = h_flex()
        .items_center()
        .justify_between()
        .gap_1p5()
        .flex_wrap()
        .px_2p5()
        .py_1p5()
        .border_b_1()
        .border_color(theme.border)
        .bg(theme.secondary.opacity(0.55))
        .child(
            h_flex()
                .flex_1()
                .min_w(px(220.))
                .items_center()
                .gap_1p5()
                .flex_wrap()
                .child(
                    div()
                        .flex_1()
                        .min_w(px(150.))
                        .child(search_input(&modal.search, tr::search_process())),
                )
                .child(filter_chips),
        )
        .child(
            h_flex()
                .items_center()
                .gap_1()
                .flex_shrink_0()
                .child(
                    Button::new("proc-inline-select-all")
                        .dense()
                        .text_label(tr::proc_select_all(filtered.len()))
                        .disabled(filtered.is_empty() || modal.loading)
                        .on_click(cx.listener(|this, _, _, cx| {
                            let visible = this
                                .proc_modal
                                .as_ref()
                                .map(|m| m.visible_keys(cx))
                                .unwrap_or_default();
                            if let Some(m) = &mut this.proc_modal {
                                for key in visible {
                                    m.selected_keys.insert(key);
                                }
                            }
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("proc-inline-clear-sel")
                        .dense()
                        .ghost()
                        .text_label(tr::proc_clear_sel())
                        .disabled(selected_count == 0)
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Some(m) = &mut this.proc_modal {
                                m.selected_keys.clear();
                                m.last_anchor_key = None;
                            }
                            cx.notify();
                        })),
                )
                .child(refresh_button(
                    "proc-inline-refresh-spin",
                    Button::new("proc-inline-refresh")
                        .dense()
                        .ghost()
                        .icon(IconName::RefreshCw)
                        .tooltip(tr::reread())
                        .disabled(modal.loading),
                    cx.listener(|this, _, _, cx| {
                        if let Some(m) = &mut this.proc_modal {
                            if !m.loading {
                                let gen = m.generation.wrapping_add(1);
                                m.generation = gen;
                                m.loading = true;
                                capture_snapshot(this, gen, cx);
                                cx.notify();
                            }
                        }
                    }),
                    IconName::RefreshCw,
                    modal.loading,
                    cx,
                ))
                .child(
                    Button::new("proc-inline-close")
                        .dense()
                        .ghost()
                        .icon(IconName::Close)
                        .accessibility_label(common::close())
                        .tooltip(common::close())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.proc_modal = None;
                            cx.notify();
                        })),
                ),
        );

    let col_header = h_flex()
        .h(px(26.))
        .items_center()
        .gap_2()
        .px_2p5()
        .bg(theme.muted.opacity(0.45))
        .border_b_1()
        .border_color(theme.border)
        .child(div().w(px(18.)).flex_shrink_0())
        .child(
            div()
                .flex_1()
                .min_w(px(130.))
                .text_size(tokens::CAPTION)
                .font_semibold()
                .text_color(theme.muted_foreground)
                .child(tr::proc_col_app()),
        )
        .child(
            div()
                .w(rate_w)
                .flex_shrink_0()
                .text_size(tokens::CAPTION)
                .font_semibold()
                .text_color(theme.muted_foreground)
                .child(tr::proc_col_rate()),
        )
        .child(
            div()
                .w(ports_w)
                .flex_shrink_0()
                .text_size(tokens::CAPTION)
                .font_semibold()
                .text_color(theme.muted_foreground)
                .child(tr::proc_col_ports()),
        )
        .when(!hide_nic, |row| {
            row.child(
                div()
                    .w(px(96.))
                    .flex_shrink_0()
                    .text_size(tokens::CAPTION)
                    .font_semibold()
                    .text_color(theme.muted_foreground)
                    .child(tr::proc_col_nic()),
            )
        })
        .when(!hide_pid, |row| {
            row.child(
                div()
                    .w(pid_w)
                    .flex_shrink_0()
                    .text_right()
                    .text_size(tokens::CAPTION)
                    .font_semibold()
                    .text_color(theme.muted_foreground)
                    .child(tr::proc_col_pid()),
            )
        });

    let list_body = v_flex()
        .id("proc-inline-scroll")
        .h(px(236.))
        .w_full()
        .overflow_y_scrollbar()
        .when(modal.loading && modal.items.is_empty(), |col| {
            col.child(div().p_3().child(hint(tr::proc_snapshot_wait(), cx)))
        })
        .when(!modal.loading && modal.items.is_empty(), |col| {
            col.child(div().p_3().child(hint(tr::no_processes(), cx)))
        })
        .when(
            !modal.loading && !modal.items.is_empty() && filtered.is_empty(),
            |col| col.child(div().p_3().child(hint(tr::no_matching_process(), cx))),
        )
        .children(filtered.iter().enumerate().map(|(idx, item)| {
            proc_row(
                modal, item, idx, hide_nic, hide_pid, rate_w, ports_w, pid_w, cx,
            )
        }));

    let footer = render_footer(app, modal, filtered.len(), selected_count, cx);

    Some(
        v_flex()
            .w_full()
            .rounded(tokens::SUBCARD_RADIUS)
            .bg(theme.background.opacity(0.68))
            .border_1()
            .border_color(theme.border)
            .overflow_hidden()
            .child(toolbar)
            .child(col_header)
            .child(list_body)
            .child(footer),
    )
}

#[allow(clippy::too_many_arguments)]
fn proc_row(
    modal: &ProcModalState,
    item: &AppProcessSnapshot,
    index: usize,
    hide_nic: bool,
    hide_pid: bool,
    rate_w: Pixels,
    ports_w: Pixels,
    pid_w: Pixels,
    cx: &Context<ProxyFilterApp>,
) -> Stateful<Div> {
    let theme = cx.theme().clone();
    let key = row_key(item);
    let selected = modal.selected_keys.contains(&key);
    let click_key = key.clone();

    let checkbox_box = div()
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
        .when(selected, |b| {
            b.bg(theme.primary).child(
                Icon::new(IconName::Check)
                    .with_size(px(10.))
                    .text_color(theme.primary_foreground),
            )
        });

    let app_cell = h_flex()
        .flex_1()
        .min_w(px(130.))
        .items_center()
        .gap_1p5()
        .overflow_hidden()
        .child(app_icons::app_icon(&item.path, &item.name, 15., cx))
        .child(
            div()
                .text_size(tokens::CAPTION)
                .font_semibold()
                .flex_shrink_0()
                .child(item.name.clone()),
        )
        .when(item.proxy_core, |row| {
            row.child(tag_pill("CORE", TagTone::Warning, cx))
        })
        .when(!item.path.is_empty(), |row| {
            row.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(tokens::CAPTION)
                    .text_color(theme.muted_foreground)
                    .truncate()
                    .child(item.path.clone()),
            )
        });

    let rate_cell = if item.total_bps() > 0 {
        div()
            .w(rate_w)
            .flex_shrink_0()
            .text_size(tokens::CAPTION)
            .font_semibold()
            .text_color(theme.primary)
            .truncate()
            .child(format!(
                "↓{} ↑{}",
                format_bps(item.down_bps),
                format_bps(item.up_bps)
            ))
    } else {
        div()
            .w(rate_w)
            .flex_shrink_0()
            .text_size(tokens::CAPTION)
            .text_color(theme.muted_foreground)
            .child(tr::proc_idle())
    };

    let ports_cell = div()
        .w(ports_w)
        .flex_shrink_0()
        .text_size(tokens::CAPTION)
        .text_color(if item.ports.is_empty() {
            theme.muted_foreground
        } else {
            theme.foreground
        })
        .truncate()
        .child(format_ports(&item.ports));

    let nic_text = if item.interfaces.is_empty() {
        "—".to_owned()
    } else {
        item.interfaces.join(", ")
    };
    let nic_cell = div()
        .w(px(96.))
        .flex_shrink_0()
        .text_size(tokens::CAPTION)
        .text_color(if item.interfaces.is_empty() {
            theme.muted_foreground
        } else {
            theme.foreground
        })
        .truncate()
        .child(nic_text);

    let pid_text = if item.pids.len() > 1 {
        format!("{} ({})", item.pids[0], item.pids.len())
    } else if let Some(&pid) = item.pids.first() {
        pid.to_string()
    } else {
        "—".to_owned()
    };
    let pid_cell = div()
        .w(pid_w)
        .flex_shrink_0()
        .text_right()
        .text_size(tokens::CAPTION)
        .text_color(theme.muted_foreground)
        .truncate()
        .child(pid_text);

    h_flex()
        .id(("proc-snap-row", index))
        .tab_index(0)
        .role(Role::CheckBox)
        .aria_label(item.name.clone())
        .aria_toggled(if selected {
            Toggled::True
        } else {
            Toggled::False
        })
        .focus_visible(|s| s.border_1().border_color(theme.primary))
        .w_full()
        .h(px(28.))
        .items_center()
        .gap_2()
        .px_2p5()
        .border_b_1()
        .border_color(theme.border.opacity(0.4))
        .cursor_pointer()
        .when(index % 2 == 1 && !selected, |row| {
            row.bg(theme.muted.opacity(0.22))
        })
        .when(!selected, |row| {
            row.hover(|s| s.bg(theme.muted.opacity(0.55)))
        })
        .when(selected, |row| row.bg(theme.primary.opacity(0.12)))
        .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
            let keys = this
                .proc_modal
                .as_ref()
                .map(|m| m.visible_keys(cx))
                .unwrap_or_default();
            if let Some(m) = &mut this.proc_modal {
                m.apply_row_click(&click_key, event.modifiers().shift, &keys);
            }
            cx.notify();
        }))
        .child(
            div()
                .w(px(18.))
                .flex_shrink_0()
                .flex()
                .items_center()
                .child(checkbox_box),
        )
        .child(app_cell)
        .child(rate_cell)
        .child(ports_cell)
        .when(!hide_nic, |row| row.child(nic_cell))
        .when(!hide_pid, |row| row.child(pid_cell))
}

fn render_footer(
    app: &ProxyFilterApp,
    modal: &ProcModalState,
    visible_total: usize,
    selected_count: usize,
    cx: &Context<ProxyFilterApp>,
) -> Div {
    let theme = cx.theme().clone();
    let has_selection = selected_count > 0;
    let default_proxy = default_proxy_target(app);

    let summary = if modal.loading {
        tr::proc_snapshot_wait().to_owned()
    } else {
        tr::proc_summary(&modal.captured_at, visible_total, selected_count)
    };
    let left = match modal.target {
        ProcModalTarget::DraftApps => hint(summary, cx),
        ProcModalTarget::QuickCreate => h_flex()
            .items_center()
            .gap_3()
            .flex_wrap()
            .child(hint(summary, cx))
            .child(
                Checkbox::new("proc-inline-include-ports")
                    .checked(modal.include_ports)
                    .label(tr::proc_include_ports())
                    .on_click(cx.listener(|this, next: &bool, _, cx| {
                        if let Some(m) = &mut this.proc_modal {
                            m.include_ports = *next;
                        }
                        cx.notify();
                    })),
            ),
    };

    let mut right = h_flex().items_center().gap_1p5().flex_wrap();
    match modal.target {
        ProcModalTarget::DraftApps => {
            right = right.child(
                Button::new("proc-inline-apply-apps")
                    .dense()
                    .primary()
                    .text_label(ptr::added_apps(selected_count))
                    .disabled(!has_selection)
                    .on_click(cx.listener(|this, _, window, cx| {
                        let Some(m) = &this.proc_modal else {
                            return;
                        };
                        let (names, _) =
                            collect_selected_names_and_ports(&m.items, &m.selected_keys, false);
                        if names.is_empty() {
                            return;
                        }
                        let count = names.len();
                        let ok = this
                            .rule
                            .as_ref()
                            .is_none_or(|draft| draft.apps.append_terms(&names, window, cx));
                        this.proc_modal = None;
                        if ok {
                            this.message(ptr::appended_processes(count));
                        } else {
                            this.error(ptr::invalid_app_condition());
                        }
                        cx.notify();
                    })),
            );
        }
        ProcModalTarget::QuickCreate => {
            let quick_btn =
                |id: &'static str, label: &'static str, action_kind: Option<RuleAction>| {
                    let enabled = has_selection && action_kind.is_some();
                    let mut btn = Button::new(id).dense();
                    if matches!(action_kind, Some(RuleAction::Proxy(_))) {
                        btn = btn.primary();
                    }
                    btn.text_label(label)
                        .disabled(!enabled)
                        .when(action_kind.is_none(), |b| {
                            b.tooltip(tr::proxy_node_missing())
                        })
                        .on_click(cx.listener(move |this, _, window, cx| {
                            if let Some(action) = action_kind.clone() {
                                apply_quick_rule_from_modal(this, action, window, cx);
                            }
                        }))
                };
            right = right
                .child(quick_btn(
                    "proc-inline-quick-proxy",
                    tr::proc_create_proxy(),
                    default_proxy.map(RuleAction::Proxy),
                ))
                .child(quick_btn(
                    "proc-inline-quick-direct",
                    tr::proc_create_direct(),
                    Some(RuleAction::Direct),
                ))
                .child(quick_btn(
                    "proc-inline-quick-block",
                    tr::proc_create_block(),
                    Some(RuleAction::Block),
                ))
                .child(
                    Button::new("proc-inline-open-draft")
                        .dense()
                        .text_label(tr::proc_open_draft(selected_count))
                        .disabled(!has_selection)
                        .on_click(cx.listener(|this, _, window, cx| {
                            open_draft_from_modal(this, window, cx);
                        })),
                );
        }
    }

    h_flex()
        .items_center()
        .justify_between()
        .gap_2()
        .flex_wrap()
        .px_2p5()
        .py_1p5()
        .border_t_1()
        .border_color(theme.border)
        .bg(theme.muted.opacity(0.3))
        .child(left)
        .child(right)
}

fn open_draft_from_modal(
    app: &mut ProxyFilterApp,
    window: &mut Window,
    cx: &mut Context<ProxyFilterApp>,
) {
    let Some(modal) = app.proc_modal.take() else {
        return;
    };
    let (names, ports) =
        collect_selected_names_and_ports(&modal.items, &modal.selected_keys, modal.include_ports);
    if names.is_empty() {
        return;
    }
    let default_action = default_proxy_target(app)
        .map(RuleAction::Proxy)
        .unwrap_or(RuleAction::Direct);
    let seed = RuleSeed {
        name: seed_name(&names),
        apps: names.join("; "),
        hosts: String::new(),
        ports,
        protocol: TransportProtocol::Any,
        action: default_action,
        place: PlaceChoice::Top,
    };
    app.begin_rule_seed(seed, window, cx);
}

fn apply_quick_rule_from_modal(
    app: &mut ProxyFilterApp,
    action: RuleAction,
    window: &mut Window,
    cx: &mut Context<ProxyFilterApp>,
) {
    let frame = app.frame();
    if !app.allows(frame) {
        return;
    }
    let Some(modal) = app.proc_modal.as_ref() else {
        return;
    };
    let (names, ports_str) =
        collect_selected_names_and_ports(&modal.items, &modal.selected_keys, modal.include_ports);
    if names.is_empty() {
        return;
    }
    let processes = match split_terms(&names.join("; ")) {
        Ok(list) if !list.is_empty() => list,
        _ => {
            app.error(ptr::invalid_app_condition());
            return;
        }
    };
    let ports = if ports_str.is_empty() {
        Vec::new()
    } else {
        split_terms(&ports_str).unwrap_or_default()
    };

    let rule_id = fresh_id("rule");
    let mut cfg = app.core.config.read().clone();
    let priority = cfg
        .rules
        .iter()
        .map(|r| r.priority)
        .chain(cfg.default_rule_priority)
        .max()
        .map(|max_p| max_p.saturating_add(10))
        .unwrap_or(10);
    let rule = RoutingRule {
        id: rule_id.clone(),
        name: seed_name(&names),
        enabled: true,
        priority,
        processes,
        domains: Vec::new(),
        cidrs: Vec::new(),
        ports,
        protocol: TransportProtocol::Any,
        action,
        via_nic: None,
        nic_missing_policy: Default::default(),
        udp_action: None,
        match_any_host: false,
        group: None,
        tags: vec![],
        hit_count: 0,
    };
    cfg.rules.insert(0, rule);
    sort_preserving_priorities(&mut cfg.rules);
    app.proc_modal = None;
    app.apply_async(
        frame,
        cfg,
        rule_editor::saved(),
        window,
        cx,
        move |app, ok, _| {
            if ok {
                app.reveal_saved_rule(&rule_id);
            }
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snap(name: &str, down_bps: u64, ports: Vec<AppPortEntry>) -> AppProcessSnapshot {
        AppProcessSnapshot {
            name: name.into(),
            path: format!(r"C:\Apps\{name}"),
            pids: vec![100],
            proxy_core: false,
            down_bps,
            up_bps: 0,
            down_bytes: 0,
            up_bytes: 0,
            socket_count: ports.len(),
            ports,
            interfaces: vec!["Ethernet".into()],
        }
    }

    #[::core::prelude::v1::test]
    fn shift_click_selects_contiguous_range_forwards_and_backwards() {
        let keys: Vec<String> = ["a", "b", "c", "d"]
            .into_iter()
            .map(str::to_owned)
            .collect();
        let mut selected = HashSet::new();
        let mut anchor = None;

        apply_selection_click(&mut selected, &mut anchor, "b", false, &keys);
        apply_selection_click(&mut selected, &mut anchor, "d", true, &keys);
        assert!(selected.contains("b") && selected.contains("c") && selected.contains("d"));
        assert!(!selected.contains("a"));

        selected.clear();
        anchor = None;
        apply_selection_click(&mut selected, &mut anchor, "d", false, &keys);
        apply_selection_click(&mut selected, &mut anchor, "a", true, &keys);
        assert_eq!(selected.len(), 4);
    }

    #[::core::prelude::v1::test]
    fn quick_filters_narrow_to_traffic_and_active_ports() {
        let items = vec![
            snap(
                "chrome.exe",
                1200,
                vec![AppPortEntry {
                    protocol: TransportProtocol::Tcp,
                    port: 443,
                    is_listen: false,
                }],
            ),
            snap(
                "server.exe",
                0,
                vec![AppPortEntry {
                    protocol: TransportProtocol::Tcp,
                    port: 8080,
                    is_listen: true,
                }],
            ),
            snap("idle.exe", 0, vec![]),
        ];
        assert_eq!(filtered_items(&items, "", ProcQuickFilter::All).len(), 3);
        assert_eq!(
            filtered_items(&items, "", ProcQuickFilter::Traffic).len(),
            1
        );
        assert_eq!(
            filtered_items(&items, "", ProcQuickFilter::ActivePorts).len(),
            2
        );
        assert_eq!(
            filtered_items(&items, "8080", ProcQuickFilter::ActivePorts).len(),
            1
        );
    }

    #[::core::prelude::v1::test]
    fn port_collection_prefers_remote_ports_when_enabled() {
        let items = vec![
            snap(
                "chrome.exe",
                1200,
                vec![
                    AppPortEntry {
                        protocol: TransportProtocol::Tcp,
                        port: 8080,
                        is_listen: true,
                    },
                    AppPortEntry {
                        protocol: TransportProtocol::Tcp,
                        port: 443,
                        is_listen: false,
                    },
                ],
            ),
            snap("idle.exe", 0, vec![]),
        ];
        let mut selected = HashSet::new();
        selected.insert(row_key(&items[0]));

        let (names, ports) = collect_selected_names_and_ports(&items, &selected, true);
        assert_eq!(names, ["chrome.exe"]);
        assert_eq!(ports, "443");

        let (names_only, no_ports) = collect_selected_names_and_ports(&items, &selected, false);
        assert_eq!(names_only, ["chrome.exe"]);
        assert!(no_ports.is_empty());
    }
}
