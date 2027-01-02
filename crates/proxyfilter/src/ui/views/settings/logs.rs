//! Pure in-memory live diagnostic log stream sub-tab inside Settings (~10 MiB cap,
//! written to disk only when the user exports it).
mod actions;
mod groups;
mod pick;
mod row;
mod summary;

pub(in crate::ui) use actions::{escape, shortcut};
pub(in crate::ui) use pick::LogPick;

use crate::format::format_bytes;
use crate::i18n::logs as copy_tr;
use crate::i18n::settings as tr;
use crate::ui::components::{card, hint, section_header};
use crate::ui::palette;
use crate::ui::tokens::SUBCARD_RADIUS;
use crate::ui::widgets::control::{search_input, ControlExt};
use crate::ui::widgets::segmented::segmented_wrap;
use crate::ui::ProxyFilterApp;
use actions::Which;
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex,
    scroll::ScrollableElement,
    tag::Tag,
    theme::ActiveTheme,
    v_flex, Sizable,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfilter_core::mem_log::analysis;
use proxyfilter_core::{MemLogCategory, MemLogLevel};
use std::rc::Rc;

const RENDER_LIMIT: usize = 250;
const ANALYSIS_LIMIT: usize = 2_000;

/// The key that picks several lines, as the hint names it.
const PICK_KEY: &str = if cfg!(target_os = "macos") {
    "⌘"
} else {
    "Ctrl"
};

fn level_name(level: MemLogLevel) -> &'static str {
    match level {
        MemLogLevel::Info => "INFO",
        MemLogLevel::Warn => "WARN",
        MemLogLevel::Error => "ERR",
    }
}

fn category_label(cat: MemLogCategory) -> &'static str {
    match cat {
        MemLogCategory::Connection => tr::live_logs_filter_conn(),
        MemLogCategory::Bypass => tr::live_logs_filter_bypass(),
        MemLogCategory::Engine => tr::live_logs_filter_engine(),
        MemLogCategory::Error => tr::live_logs_filter_error(),
    }
}

pub(super) fn render(app: &ProxyFilterApp, cx: &mut Context<ProxyFilterApp>) -> Div {
    let query = app.mem_log_search.text(cx);
    let held = actions::held(app);
    let picked = held.map_or(0, |_| app.log_pick.len());
    let filters = actions::extra_filters(app);
    let snap = app.core.telemetry.mem_logs().snapshot_upto(
        &query,
        app.mem_log_category,
        ANALYSIS_LIMIT,
        held,
    );
    let analysis_capped = snap.entries.len() == ANALYSIS_LIMIT;
    let base_summary = analysis::summarize(&snap.entries);
    let filtered_entries: Vec<_> = if filters.is_empty() {
        snap.entries
    } else {
        snap.entries
            .into_iter()
            .filter(|entry| filters.matches(entry))
            .collect()
    };
    let group_summary = if filters.is_empty() {
        None
    } else {
        Some(analysis::summarize(&filtered_entries))
    };
    let groups_ref = group_summary
        .as_ref()
        .map_or(&base_summary.groups, |s| &s.groups);
    let visible_count = filtered_entries.len().min(RENDER_LIMIT);

    let mut summary = tr::live_logs_summary(
        format_bytes(snap.used_bytes as u64),
        format_bytes(snap.max_bytes as u64),
    );
    if snap.auto_clear_count > 0 {
        summary = format!(
            "{summary} · {}",
            tr::live_logs_cleared_note(snap.auto_clear_count)
        );
    }

    let clear = Button::new("clear-live-mem-logs")
        .danger()
        .icon(AssetIcon::Trash)
        .text_label(tr::live_logs_clear())
        .on_click(cx.listener(|this, _, _, cx| {
            this.core.telemetry.mem_logs().clear();
            this.log_pick.clear();
            this.mem_log_level = None;
            this.mem_log_app_filter = None;
            this.mem_log_group_key = None;
            cx.notify();
        }));

    let copy_picked = Button::new("copy-picked-logs")
        .primary()
        .icon(AssetIcon::Copy)
        .text_label(copy_tr::copy_picked(picked))
        .on_click(cx.listener(|this, _, _, cx| actions::copy(this, Which::Picked, cx)));
    let drop_picks = Button::new("clear-picked-logs")
        .text_label(copy_tr::clear_pick())
        .on_click(cx.listener(|this, _, _, cx| {
            this.log_pick.clear();
            cx.notify();
        }));
    let copy_all = Button::new("copy-all-logs")
        .icon(AssetIcon::Copy)
        .text_label(copy_tr::copy_all())
        .on_click(cx.listener(|this, _, _, cx| actions::copy(this, Which::All, cx)));
    let export = Button::new("export-logs")
        .icon(AssetIcon::FileDown)
        .text_label(copy_tr::export())
        .on_click(cx.listener(|this, _, window, cx| actions::export(this, window, cx)));

    let theme = cx.theme();
    let ram_tag = Tag::custom(
        theme.info.opacity(0.14),
        theme.foreground,
        theme.info.opacity(0.5),
    )
    .small()
    .child(tr::live_logs_ram_only());

    let right_controls = h_flex()
        .flex_wrap()
        .items_center()
        .gap_2()
        .child(ram_tag)
        .when(picked > 0, |controls| {
            controls.child(copy_picked).child(drop_picks)
        })
        .child(copy_all)
        .child(export)
        .child(clear)
        .into_any_element();

    let mut note = if app.mem_log_grouped {
        copy_tr::group_hint().to_owned()
    } else if picked > 0 {
        copy_tr::picked_hint(picked)
    } else {
        copy_tr::pick_hint(PICK_KEY)
    };
    if !app.mem_log_grouped && visible_count == RENDER_LIMIT {
        note = format!("{note} {}", copy_tr::shown_limit(RENDER_LIMIT));
    }
    if analysis_capped {
        note = format!("{note} {}", copy_tr::analysis_limit(ANALYSIS_LIMIT));
    }

    let header = card(cx)
        .gap_3()
        .child(section_header(
            tr::live_logs_title(),
            summary,
            Some(right_controls),
            cx,
        ))
        .child(
            h_flex()
                .flex_wrap()
                .items_center()
                .gap_2()
                .child(div().flex_1().min_w(px(220.)).child(search_input(
                    &app.mem_log_search.entity(),
                    tr::live_logs_search_placeholder(),
                )))
                .child(segmented_wrap(
                    "live-log-view-mode",
                    &[
                        (false, copy_tr::view_stream()),
                        (true, copy_tr::view_grouped()),
                    ],
                    app.mem_log_grouped,
                    |this, grouped, _, _| {
                        this.mem_log_grouped = grouped;
                        this.log_pick.clear();
                    },
                    cx,
                ))
                .child(segmented_wrap(
                    "live-log-cat",
                    &[
                        (None, tr::live_logs_filter_all()),
                        (
                            Some(MemLogCategory::Connection),
                            tr::live_logs_filter_conn(),
                        ),
                        (Some(MemLogCategory::Bypass), tr::live_logs_filter_bypass()),
                        (Some(MemLogCategory::Engine), tr::live_logs_filter_engine()),
                        (Some(MemLogCategory::Error), tr::live_logs_filter_error()),
                    ],
                    app.mem_log_category,
                    |this, cat, _, _| {
                        this.mem_log_category = cat;
                        this.log_pick.clear();
                    },
                    cx,
                )),
        )
        .child(hint(note, cx));

    let overview = (base_summary.total_entries > 0 || !filters.is_empty())
        .then(|| summary::render(app, &base_summary, filters, cx));

    let list_body = if filtered_entries.is_empty() {
        card(cx)
            .py_8()
            .items_center()
            .child(hint(tr::live_logs_empty(), cx))
    } else if app.mem_log_grouped {
        groups::render(groups_ref, cx)
    } else {
        let mut shown = filtered_entries;
        shown.truncate(RENDER_LIMIT);
        let listed = row::Listed {
            newest: shown[0].seq,
            picked,
        };
        let entries = Rc::new(shown);
        let count = entries.len();
        let rows = uniform_list(
            "mem-logs-list",
            count,
            cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                range
                    .filter_map(|ix| entries.get(ix))
                    .map(|entry| {
                        let on = picked > 0 && this.log_pick.holds(entry.seq);
                        row::render(entry, on, listed, cx)
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(&app.mem_log_scroll)
        .size_full();
        card(cx).p_2().child(
            div()
                .id("mem-logs-scroll")
                .relative()
                .w_full()
                .h(px(420.))
                .rounded(SUBCARD_RADIUS)
                .bg(palette::track(cx))
                .overflow_hidden()
                .child(rows)
                .vertical_scrollbar(&app.mem_log_scroll),
        )
    };

    v_flex()
        .gap_3()
        .child(header)
        .when_some(overview, |col, card| col.child(card))
        .child(list_body)
}
