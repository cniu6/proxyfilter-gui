//! Pure in-memory live diagnostic log stream sub-tab inside Settings (~10 MiB cap, never on disk).
use crate::format::format_bytes;
use crate::i18n::settings as tr;
use crate::ui::components::{card, hint, section_header};
use crate::ui::palette;
use crate::ui::tokens::{BADGE_TEXT, CAPTION, SUBCARD_RADIUS};
use crate::ui::widgets::segmented::segmented;
use crate::ui::ProxyFilterApp;
use chrono::Local;
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex,
    input::Input,
    scroll::ScrollableElement,
    tag::Tag,
    theme::ActiveTheme,
    v_flex, IconName, Sizable, StyledExt,
};
use gpui_kit::*;
use proxyfilter_core::{MemLogCategory, MemLogLevel};

const RENDER_LIMIT: usize = 250;

fn format_ts(ms: u64) -> String {
    chrono::DateTime::from_timestamp_millis(ms as i64)
        .map(|dt| dt.with_timezone(&Local).format("%H:%M:%S%.3f").to_string())
        .unwrap_or_else(|| "00:00:00.000".to_owned())
}

fn level_tag(level: MemLogLevel, cx: &App) -> (&'static str, Hsla) {
    let theme = cx.theme();
    match level {
        MemLogLevel::Info => ("INFO", theme.info),
        MemLogLevel::Warn => ("WARN", theme.warning),
        MemLogLevel::Error => ("ERR", theme.danger),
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
    let theme = cx.theme();
    let query = app.mem_log_search.text(cx);
    let snap = app
        .core
        .telemetry
        .mem_logs()
        .snapshot(&query, app.mem_log_category, RENDER_LIMIT);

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
        .small()
        .danger()
        .icon(AssetIcon::Trash)
        .label(tr::live_logs_clear())
        .on_click(cx.listener(|this, _, _, cx| {
            this.core.telemetry.mem_logs().clear();
            cx.notify();
        }));

    let ram_tag = Tag::custom(
        theme.info.opacity(0.14),
        theme.foreground,
        theme.info.opacity(0.5),
    )
    .small()
    .child(tr::live_logs_ram_only());

    let right_controls = h_flex()
        .items_center()
        .gap_2()
        .child(ram_tag)
        .child(clear)
        .into_any_element();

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
                .child(
                    div().flex_1().min_w(px(220.)).child(
                        Input::new(&app.mem_log_search.entity())
                            .small()
                            .prefix(IconName::Search)
                            .aria_label(tr::live_logs_search_placeholder()),
                    ),
                )
                .child(segmented(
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
                    },
                    cx,
                )),
        );

    let list_body = if snap.entries.is_empty() {
        card(cx)
            .py_8()
            .items_center()
            .child(hint(tr::live_logs_empty(), cx))
    } else {
        let rows = snap.entries.iter().map(|entry| {
            let (lvl_text, lvl_color) = level_tag(entry.level, cx);
            h_flex()
                .items_start()
                .gap_2()
                .py_1p5()
                .px_2()
                .border_b_1()
                .border_color(theme.border)
                .child(
                    div()
                        .text_size(CAPTION)
                        .text_color(theme.muted_foreground)
                        .flex_shrink_0()
                        .child(format_ts(entry.timestamp_ms)),
                )
                .child(
                    div()
                        .px_1p5()
                        .py_0p5()
                        .rounded(px(4.))
                        .bg(lvl_color.opacity(0.16))
                        .text_size(BADGE_TEXT)
                        .font_semibold()
                        .text_color(lvl_color)
                        .flex_shrink_0()
                        .child(lvl_text),
                )
                .child(
                    Tag::secondary()
                        .small()
                        .child(category_label(entry.category)),
                )
                .child(
                    div()
                        .max_w(px(150.))
                        .truncate()
                        .px_1p5()
                        .py_0p5()
                        .rounded(px(4.))
                        .bg(palette::track(cx))
                        .text_size(CAPTION)
                        .font_medium()
                        .text_color(theme.foreground)
                        .flex_shrink_0()
                        .child(if entry.target.is_empty() {
                            "-".to_owned()
                        } else {
                            entry.target.clone()
                        }),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(CAPTION)
                        .text_color(theme.foreground)
                        .child(entry.message.clone()),
                )
        });
        card(cx).p_2().child(
            v_flex()
                .id("mem-logs-scroll")
                .max_h(px(460.))
                .overflow_y_scrollbar()
                .rounded(SUBCARD_RADIUS)
                .bg(palette::track(cx))
                .children(rows),
        )
    };

    v_flex().gap_3().child(header).child(list_body)
}
