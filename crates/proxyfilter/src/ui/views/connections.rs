//! Session counters, unified List/Cards/Compact views, snapshot pause,
//! click-to-copy, category filters, and multi-column sorting.
pub(in crate::ui) mod display;
pub(in crate::ui) mod table;
#[cfg(test)]
mod tests;

use crate::format::{format_bps, format_bytes};
use crate::i18n::{common, connections as tr, overview};
use crate::ui::app_icons;
use crate::ui::components::{card, hint, mono_box, section_header};
use crate::ui::palette;
use crate::ui::widgets::{picker, segmented};
use crate::ui::{ProtoFilter, ProxyFilterApp};
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex,
    input::Input,
    menu::{DropdownMenu, PopupMenuItem},
    theme::ActiveTheme,
    v_flex, IconName, Sizable, StyledExt,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfilter_core::{ConnectionRecord, ConnectionState, TelemetrySnapshot, TransportProtocol};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ConnectionStyle {
    #[default]
    List,
    Cards,
    Compact,
}

impl ConnectionStyle {
    pub const ALL: [Self; 3] = [Self::List, Self::Cards, Self::Compact];

    pub(crate) fn key(self) -> &'static str {
        match self {
            Self::List => "list",
            Self::Cards => "cards",
            Self::Compact => "compact",
        }
    }

    pub(crate) fn parse(value: &str) -> Self {
        match value {
            "cards" => Self::Cards,
            "compact" => Self::Compact,
            _ => Self::List,
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::List => tr::style_list(),
            Self::Cards => tr::style_cards(),
            Self::Compact => tr::style_compact(),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(in crate::ui) enum ConnStateFilter {
    #[default]
    All,
    Active,
    Closed,
    Blocked,
    Error,
}

impl ConnStateFilter {
    const ALL: [Self; 5] = [
        Self::All,
        Self::Active,
        Self::Closed,
        Self::Blocked,
        Self::Error,
    ];

    fn matches(self, state: ConnectionState) -> bool {
        match self {
            Self::All => true,
            Self::Active => state == ConnectionState::Active,
            Self::Closed => state == ConnectionState::Closed,
            Self::Blocked => state == ConnectionState::Blocked,
            Self::Error => state == ConnectionState::Error,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::All => tr::status_all(),
            Self::Active => tr::active(),
            Self::Closed => tr::closed(),
            Self::Blocked => tr::blocked(),
            Self::Error => tr::failed(),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(in crate::ui) enum ConnSort {
    #[default]
    Default,
    Latest,
    App,
    Target,
    Protocol,
    Rule,
    State,
    DownBytes,
    UpBytes,
    TotalBytes,
    Duration,
}

impl ConnSort {
    const ALL: [Self; 11] = [
        Self::Default,
        Self::Latest,
        Self::App,
        Self::Target,
        Self::Protocol,
        Self::Rule,
        Self::State,
        Self::DownBytes,
        Self::UpBytes,
        Self::TotalBytes,
        Self::Duration,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::Default => tr::sort_default(),
            Self::Latest => tr::sort_latest(),
            Self::App => tr::sort_app(),
            Self::Target => tr::sort_target(),
            Self::Protocol => tr::sort_protocol(),
            Self::Rule => tr::sort_rule(),
            Self::State => tr::sort_state(),
            Self::DownBytes => tr::sort_down(),
            Self::UpBytes => tr::sort_up(),
            Self::TotalBytes => tr::sort_total(),
            Self::Duration => tr::sort_duration(),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Mode {
    List,
    Details(u64),
    Logs,
}

impl Mode {
    // An active record may later reappear as a terminal one. Forget the ID as
    // soon as it leaves the displayed snapshot rather than reopening it later.
    fn reconcile(&mut self, rows: &[&ConnectionRecord]) {
        if let Self::Details(id) = *self {
            if !rows.iter().any(|row| row.id == id) {
                *self = Self::List;
            }
        }
    }
}

fn matches_filter(filter: ProtoFilter, protocol: TransportProtocol) -> bool {
    match filter {
        ProtoFilter::All => true,
        ProtoFilter::Tcp => protocol == TransportProtocol::Tcp,
        ProtoFilter::Udp => protocol == TransportProtocol::Udp,
        ProtoFilter::Quic => protocol == TransportProtocol::Quic,
    }
}

pub(super) fn filter_and_sort_rows<'a>(
    records: &'a [ConnectionRecord],
    proto: ProtoFilter,
    state_filter: ConnStateFilter,
    search: &str,
    sort: ConnSort,
    desc: bool,
) -> Vec<&'a ConnectionRecord> {
    let needle = search.trim().to_ascii_lowercase();
    let mut rows: Vec<&ConnectionRecord> = records
        .iter()
        .filter(|row| {
            matches_filter(proto, row.protocol)
                && state_filter.matches(row.state)
                && matches_search(row, &needle)
        })
        .collect();
    if sort == ConnSort::Default {
        if !desc {
            rows.reverse();
        }
        return rows;
    }
    rows.sort_by(|a, b| {
        let ord = match sort {
            ConnSort::Default => std::cmp::Ordering::Equal,
            ConnSort::Latest => a.timestamp_ms.cmp(&b.timestamp_ms).then(a.id.cmp(&b.id)),
            ConnSort::App => display::process_name(a)
                .to_ascii_lowercase()
                .cmp(&display::process_name(b).to_ascii_lowercase())
                .then(a.id.cmp(&b.id)),
            ConnSort::Target => a
                .dst_host
                .to_ascii_lowercase()
                .cmp(&b.dst_host.to_ascii_lowercase())
                .then(a.dst_port.cmp(&b.dst_port))
                .then(a.id.cmp(&b.id)),
            ConnSort::Protocol => common::transport(a.protocol)
                .cmp(common::transport(b.protocol))
                .then(a.id.cmp(&b.id)),
            ConnSort::Rule => display::rule(a)
                .to_ascii_lowercase()
                .cmp(&display::rule(b).to_ascii_lowercase())
                .then_with(|| {
                    display::action(a)
                        .to_ascii_lowercase()
                        .cmp(&display::action(b).to_ascii_lowercase())
                })
                .then(a.id.cmp(&b.id)),
            ConnSort::State => {
                let rank = |s: ConnectionState| match s {
                    ConnectionState::Active => 0u8,
                    ConnectionState::Blocked => 1,
                    ConnectionState::Error => 2,
                    ConnectionState::Closed => 3,
                };
                rank(a.state).cmp(&rank(b.state)).then(a.id.cmp(&b.id))
            }
            ConnSort::DownBytes => a.down_bytes.cmp(&b.down_bytes).then(a.id.cmp(&b.id)),
            ConnSort::UpBytes => a.up_bytes.cmp(&b.up_bytes).then(a.id.cmp(&b.id)),
            ConnSort::TotalBytes => a
                .down_bytes
                .saturating_add(a.up_bytes)
                .cmp(&b.down_bytes.saturating_add(b.up_bytes))
                .then(a.id.cmp(&b.id)),
            ConnSort::Duration => a.lifetime_ms.cmp(&b.lifetime_ms).then(a.id.cmp(&b.id)),
        };
        if desc {
            ord.reverse()
        } else {
            ord
        }
    });
    rows
}

fn matches_search(row: &ConnectionRecord, needle: &str) -> bool {
    if needle.is_empty() {
        return true;
    }
    row.process_name.to_ascii_lowercase().contains(needle)
        || display::process_name(row)
            .to_ascii_lowercase()
            .contains(needle)
        || row.dst_host.to_ascii_lowercase().contains(needle)
        || row.dst_port.to_string().contains(needle)
        || display::rule(row).to_ascii_lowercase().contains(needle)
        || display::action(row).to_ascii_lowercase().contains(needle)
}

/// Keep the protocol choice in the window; expanded details and logs are local
/// to consecutive frames of this page only.
pub fn render(app: &ProxyFilterApp, cx: &mut Context<ProxyFilterApp>) -> impl IntoElement {
    Records {
        owner: cx.weak_entity(),
        protocol: app.proto_filter,
        style: app.conn_style,
        state_filter: app.conn_state_filter,
        sort: app.conn_sort,
        sort_desc: app.conn_sort_desc,
        paused: app.conn_paused,
        copied_id: app.conn_copied_id,
        filters: filters(app, cx),
        search_box: Input::new(&app.conn_search.entity())
            .small()
            .into_any_element(),
    }
}

#[derive(IntoElement)]
struct Records {
    owner: WeakEntity<ProxyFilterApp>,
    protocol: ProtoFilter,
    style: ConnectionStyle,
    state_filter: ConnStateFilter,
    sort: ConnSort,
    sort_desc: bool,
    paused: bool,
    copied_id: Option<u64>,
    filters: Div,
    search_box: AnyElement,
}

impl RenderOnce for Records {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Some(owner) = self.owner.upgrade() else {
            return div();
        };
        let control =
            window.use_keyed_state(("records-view", self.protocol as usize), cx, |_, _| {
                Mode::List
            });
        let app = owner.read(cx);
        let search_text = app.conn_search.text(cx);
        let snap: &TelemetrySnapshot = if self.paused {
            app.conn_frozen.as_ref().unwrap_or(&app.snapshot)
        } else {
            &app.snapshot
        };
        for rec in &snap.recent_connections {
            app_icons::warm_name_index(&rec.process_name, &rec.process_path);
        }
        let rows = filter_and_sort_rows(
            &snap.recent_connections,
            self.protocol,
            self.state_filter,
            &search_text,
            self.sort,
            self.sort_desc,
        );
        let mut mode = *control.read(cx);
        mode.reconcile(&rows);
        let direct_details = app
            .core
            .config
            .read()
            .advanced_protection
            .handle_direct_connections;

        let style_options: Vec<(ConnectionStyle, &'static str)> = ConnectionStyle::ALL
            .iter()
            .map(|s| (*s, s.label()))
            .collect();
        let style_switcher = segmented::segmented_weak(
            "conn-style",
            &style_options,
            self.style,
            false,
            &self.owner,
            |this, style, _, _| {
                this.set_conn_style(style);
            },
        );

        let pause_btn = {
            let owner_weak = self.owner.clone();
            let btn = Button::new("conn-pause-toggle")
                .small()
                .icon(if self.paused {
                    AssetIcon::Play
                } else {
                    AssetIcon::Pause
                })
                .label(if self.paused {
                    tr::resume_refresh()
                } else {
                    tr::pause_refresh()
                })
                .on_click(move |_, _, cx| {
                    let _ = owner_weak.update(cx, |this, cx| {
                        this.toggle_conn_pause();
                        cx.notify();
                    });
                });
            if self.paused {
                btn.primary()
            } else {
                btn.outline()
            }
        };

        let top_controls = h_flex()
            .items_center()
            .flex_wrap()
            .gap_1p5()
            .when(self.paused, |r| {
                r.child(
                    div()
                        .px_2()
                        .py_0p5()
                        .rounded(px(4.))
                        .bg(palette::status_tint(
                            cx.theme().warning,
                            cx.theme().is_dark(),
                        ))
                        .text_xs()
                        .font_medium()
                        .text_color(cx.theme().warning)
                        .child(tr::paused_badge()),
                )
            })
            .child(style_switcher)
            .child(pause_btn)
            .child(mode_button(mode, &control));

        let state_options: Vec<(ConnStateFilter, &'static str)> = ConnStateFilter::ALL
            .into_iter()
            .map(|f| (f, f.label()))
            .collect();
        let state_chips = segmented::segmented_weak(
            "conn-state",
            &state_options,
            self.state_filter,
            true,
            &self.owner,
            |this, f, _, _| {
                this.conn_state_filter = f;
            },
        );

        let sort_picker = {
            let owner_weak = self.owner.clone();
            let current_sort = self.sort;
            picker::trigger("conn-sort-picker", cx)
                .icon(AssetIcon::ArrowUpDown)
                .label(tr::sort_label(current_sort.label()))
                .dropdown_menu(move |mut menu, _, _| {
                    for s in ConnSort::ALL {
                        let weak = owner_weak.clone();
                        menu = menu.item(
                            PopupMenuItem::new(s.label())
                                .checked(s == current_sort)
                                .on_click(move |_, _, cx| {
                                    let _ = weak.update(cx, |this, cx| {
                                        this.set_conn_sort(s);
                                        cx.notify();
                                    });
                                }),
                        );
                    }
                    menu
                })
        };

        let sort_dir_btn = {
            let owner_weak = self.owner.clone();
            Button::new("conn-sort-dir")
                .small()
                .outline()
                .icon(if self.sort_desc {
                    IconName::ArrowDown
                } else {
                    IconName::ArrowUp
                })
                .tooltip(if self.sort_desc {
                    tr::sort_desc()
                } else {
                    tr::sort_asc()
                })
                .on_click(move |_, _, cx| {
                    let _ = owner_weak.update(cx, |this, cx| {
                        this.conn_sort_desc = !this.conn_sort_desc;
                        cx.notify();
                    });
                })
        };

        let top_bar = h_flex()
            .w_full()
            .items_center()
            .justify_between()
            .flex_wrap()
            .gap_2()
            .child(
                h_flex()
                    .items_center()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        div()
                            .text_sm()
                            .font_semibold()
                            .text_color(cx.theme().foreground)
                            .child(tr::session(snap.total_connections)),
                    )
                    .child(hint(
                        tr::totals(
                            snap.active_connections,
                            snap.closed_connections,
                            snap.blocked_connections,
                            snap.error_connections,
                        ),
                        cx,
                    )),
            )
            .child(top_controls);

        let toolbar = card(cx)
            .gap_2()
            .child(
                h_flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(v_flex().flex_1().min_w(px(200.)).child(self.search_box))
                    .child(sort_picker)
                    .child(sort_dir_btn),
            )
            .child(
                h_flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        h_flex()
                            .flex_wrap()
                            .items_center()
                            .gap_2()
                            .child(state_chips)
                            .child(self.filters),
                    )
                    .child(
                        h_flex()
                            .items_center()
                            .gap_2()
                            .child(hint(tr::copy_tip(), cx))
                            .child(hint(
                                tr::snapshot(rows.len(), snap.recent_connections.len()),
                                cx,
                            )),
                    ),
            )
            .when(!direct_details, |panel| {
                panel.child(hint(tr::private_direct(), cx))
            });

        let body = if rows.is_empty() {
            empty(snap.recent_connections.is_empty(), direct_details, cx)
        } else if mode == Mode::Logs {
            let lines = display::logs(&rows);
            card(cx)
                .child(section_header(
                    tr::logs(),
                    tr::log_limit(lines.len()),
                    None,
                    cx,
                ))
                .child(mono_box(lines, tr::no_logs(), cx))
        } else {
            table::render(
                &rows,
                app.compact,
                self.style,
                mode,
                self.sort,
                self.sort_desc,
                self.copied_id,
                &self.owner,
                &control,
                cx,
            )
        };
        let summary_footer = card(cx).py_2().px_3().child(
            h_flex()
                .items_center()
                .justify_between()
                .flex_wrap()
                .gap_2()
                .child(hint(
                    tr::summary_footer(
                        snap.active_connections,
                        format_bps(snap.current_down_bps),
                        format_bps(snap.current_up_bps),
                        format_bytes(snap.total_down_bytes),
                        format_bytes(snap.total_up_bytes),
                    ),
                    cx,
                )),
        );

        if mode != *control.read(cx) {
            control.update(cx, |value, _| *value = mode);
        }

        v_flex()
            .gap_2p5()
            .child(top_bar)
            .child(toolbar)
            .child(body)
            .child(summary_footer)
    }
}

fn empty(no_records: bool, direct_details: bool, cx: &App) -> Div {
    let (title, detail) = if !no_records {
        (tr::no_matches(), tr::change_filter())
    } else if !direct_details {
        (tr::no_details(), tr::hidden())
    } else {
        (tr::empty(), overview::listener_help())
    };
    card(cx).child(section_header(title, detail, None, cx))
}

fn mode_button(mode: Mode, control: &Entity<Mode>) -> Button {
    let (title, icon, next) = if mode == Mode::Logs {
        (tr::back(), IconName::ArrowLeft, Mode::List)
    } else {
        (tr::logs(), IconName::FileText, Mode::Logs)
    };
    let control = control.clone();
    Button::new("connection-view")
        .small()
        .outline()
        .icon(icon)
        .label(title)
        .on_click(move |_, _, cx| select(&control, next, cx))
}

fn select(control: &Entity<Mode>, mode: Mode, cx: &mut App) {
    control.update(cx, |value, cx| {
        *value = mode;
        cx.notify();
    });
}

fn filters(app: &ProxyFilterApp, cx: &Context<ProxyFilterApp>) -> Div {
    // Mixed never classifies QUIC. Only offer it for an explicit source label,
    // never by port. A previously selected filter can always be cleared.
    let quic = app.proto_filter == ProtoFilter::Quic
        || app
            .snapshot
            .recent_connections
            .iter()
            .any(|row| row.protocol == TransportProtocol::Quic);
    let mut options = vec![
        (ProtoFilter::All, common::all()),
        (ProtoFilter::Tcp, common::transport(TransportProtocol::Tcp)),
        (ProtoFilter::Udp, common::transport(TransportProtocol::Udp)),
    ];
    if quic {
        options.push((
            ProtoFilter::Quic,
            common::transport(TransportProtocol::Quic),
        ));
    }
    segmented::segmented(
        "conn-proto-filter",
        &options,
        app.proto_filter,
        |this, filter, _, _| {
            this.proto_filter = filter;
        },
        cx,
    )
}
