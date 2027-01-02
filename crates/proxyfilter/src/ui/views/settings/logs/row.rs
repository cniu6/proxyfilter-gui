//! One line of the live log: click to pick it, right-click for the menu.
use super::actions::{self, Which};
use super::{category_label, level_name};
use crate::i18n::logs as tr;
use crate::ui::palette;
use crate::ui::tokens::{BADGE_TEXT, CAPTION};
use crate::ui::widgets::dense_table::icon_action;
use crate::ui::ProxyFilterApp;
use chrono::Local;
use gpui_kit::component::{
    h_flex,
    menu::{ContextMenuExt, PopupMenu},
    tag::Tag,
    theme::ActiveTheme,
    tooltip::Tooltip,
    IconName, Sizable, StyledExt,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use proxyfilter_core::mem_log::analysis;
use proxyfilter_core::{MemLogLevel, MemoryLogEntry};

/// What every row of one paint of the list shares.
#[derive(Clone, Copy)]
pub(super) struct Listed {
    /// The newest line on screen.
    pub newest: u64,
    /// How many lines are picked.
    pub picked: usize,
}

fn format_ts(ms: u64) -> String {
    chrono::DateTime::from_timestamp_millis(ms as i64)
        .map(|dt| dt.with_timezone(&Local).format("%H:%M:%S%.3f").to_string())
        .unwrap_or_else(|| "00:00:00.000".to_owned())
}

pub(super) fn render(
    entry: &MemoryLogEntry,
    picked: bool,
    listed: Listed,
    cx: &Context<ProxyFilterApp>,
) -> AnyElement {
    let theme = cx.theme();
    let (border, muted, foreground, primary) = (
        theme.border,
        theme.muted_foreground,
        theme.foreground,
        theme.primary,
    );
    let level_color = match entry.level {
        MemLogLevel::Info => theme.info,
        MemLogLevel::Warn => theme.warning,
        MemLogLevel::Error => theme.danger,
    };
    let seq = entry.seq;
    let weak = cx.weak_entity();
    let meta = analysis::inspect(entry);
    let full_message = entry.message.clone();
    let shown_message = meta.clean_message;
    let route_tag = meta.route;
    let folded = meta.folded;
    h_flex()
        .id(("mem-log", seq))
        .h(px(28.))
        .w_full()
        .items_center()
        .gap_2()
        .px_2()
        .border_b_1()
        .border_color(border)
        .cursor_pointer()
        .when(picked, |row| row.bg(primary.opacity(0.16)))
        .child(
            div()
                .text_size(CAPTION)
                .text_color(muted)
                .flex_shrink_0()
                .child(format_ts(entry.timestamp_ms)),
        )
        .child(
            div()
                .px_1p5()
                .py_0p5()
                .rounded(px(4.))
                .bg(level_color.opacity(0.16))
                .text_size(BADGE_TEXT)
                .font_semibold()
                .text_color(level_color)
                .flex_shrink_0()
                .child(level_name(entry.level)),
        )
        .child(
            Tag::secondary()
                .small()
                .child(category_label(entry.category)),
        )
        .when_some(route_tag, |row, tag| {
            row.child(
                div()
                    .px_1p5()
                    .py_0p5()
                    .rounded(px(4.))
                    .bg(primary.opacity(0.12))
                    .text_size(BADGE_TEXT)
                    .text_color(primary)
                    .flex_shrink_0()
                    .child(tag),
            )
        })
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
                .text_color(foreground)
                .flex_shrink_0()
                .child(if entry.target.is_empty() {
                    "-".to_owned()
                } else {
                    entry.target.clone()
                }),
        )
        .child(
            div()
                .id(("mem-log-msg", seq))
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(CAPTION)
                .text_color(foreground)
                .tooltip(move |window, cx| Tooltip::new(full_message.clone()).build(window, cx))
                .child(shown_message),
        )
        .when(folded > 0, |row| {
            row.child(
                div()
                    .px_1p5()
                    .py_0p5()
                    .rounded(px(4.))
                    .bg(theme.warning.opacity(0.14))
                    .text_size(BADGE_TEXT)
                    .text_color(theme.warning)
                    .flex_shrink_0()
                    .child(tr::folded_badge(folded)),
            )
        })
        .child(
            icon_action(("mem-log-copy", seq), IconName::Copy, tr::copy_line()).on_click(
                cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    actions::copy(this, Which::One(seq), cx);
                }),
            ),
        )
        .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
            window.blur(cx);
            actions::click(this, seq, listed.newest, event.modifiers(), cx);
        }))
        .context_menu(move |menu, _, _| build_menu(menu, &weak, seq, listed.picked))
        .into_any_element()
}

fn build_menu(
    menu: PopupMenu,
    app: &WeakEntity<ProxyFilterApp>,
    seq: u64,
    picked: usize,
) -> PopupMenu {
    let copy = |which: Which| {
        let app = app.clone();
        move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
            let _ = app.update(cx, |app, cx| actions::copy(app, which, cx));
        }
    };
    use crate::ui::widgets::control::menu_item_icon;
    use gpui_kit::assets::IconName as AssetIcon;
    let app = app.clone();
    let mut menu =
        menu.item(menu_item_icon(AssetIcon::Copy, tr::copy_line()).on_click(copy(Which::One(seq))));
    if picked > 0 {
        menu = menu.item(
            menu_item_icon(AssetIcon::Copy, tr::copy_picked(picked)).on_click(copy(Which::Picked)),
        );
    }
    menu.item(menu_item_icon(AssetIcon::Copy, tr::copy_all()).on_click(copy(Which::All)))
        .item(
            menu_item_icon(AssetIcon::FileDown, tr::export()).on_click(move |_, window, cx| {
                let _ = app.update(cx, |app, cx| actions::export(app, window, cx));
            }),
        )
}
