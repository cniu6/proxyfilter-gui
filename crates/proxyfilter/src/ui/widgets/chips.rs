//! Host-condition chips: a tiny kind prefix plus the pattern text, with a
//! "+N" fold for whatever does not fit.
use crate::ui::app_icons;
use crate::ui::tokens::{BADGE_TEXT, CAPTION};
use crate::ui::views::rules::{HostItem, HostKind};
use gpui_kit::component::{h_flex, theme::ActiveTheme, tooltip::Tooltip, v_flex};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

/// One-character marker shown before the pattern so domains, ranges and
/// wildcards read differently at a glance.
pub fn host_prefix(kind: HostKind) -> &'static str {
    match kind {
        HostKind::Domain => crate::i18n::common::chip_domain(),
        HostKind::Suffix => crate::i18n::common::chip_suffix(),
        HostKind::Keyword => crate::i18n::common::chip_keyword(),
        HostKind::Ip => "IP",
        HostKind::Cidr => crate::i18n::common::chip_cidr(),
        HostKind::Range => crate::i18n::common::chip_range(),
        HostKind::Wildcard => crate::i18n::common::chip_wildcard(),
    }
}

/// Entries hidden behind the "+N" fold.
fn overflow_count(total: usize, limit: usize) -> usize {
    total.saturating_sub(limit)
}

fn overflow_label(hidden: usize) -> String {
    format!("+{hidden}")
}

/// Single bordered chip: muted prefix marker + pattern text.
pub fn host_chip(item: &HostItem, cx: &App) -> Div {
    h_flex()
        .h(px(21.))
        .items_center()
        .gap_1()
        .px_1p5()
        .rounded(px(4.))
        .border_1()
        .border_color(cx.theme().border)
        .max_w_full()
        .min_w_0()
        .overflow_hidden()
        .child(
            div()
                .flex_shrink_0()
                .text_size(BADGE_TEXT)
                .text_color(cx.theme().muted_foreground)
                .child(host_prefix(item.kind)),
        )
        .child(
            div()
                .min_w_0()
                .truncate()
                .text_size(CAPTION)
                .child(item.text.clone()),
        )
}

/// Single bordered chip for plain text values (apps, ports).
pub fn text_chip(text: impl Into<SharedString>, cx: &App) -> Div {
    h_flex()
        .h(px(21.))
        .items_center()
        .text_size(CAPTION)
        .px_1p5()
        .rounded(px(4.))
        .border_1()
        .border_color(cx.theme().border)
        .max_w_full()
        .min_w_0()
        .overflow_hidden()
        .child(div().min_w_0().truncate().child(text.into()))
}

/// Single bordered app chip that embeds the real native `.exe` icon when
/// resolved, or a crisp themed fallback badge for wildcards/uninstalled apps.
pub fn app_chip(app: &str, cx: &App) -> Div {
    let icon = if app.contains('*') || app.contains('?') {
        app_icons::app_icon("", "", 13., cx)
    } else {
        app_icons::app_icon(app, app, 13., cx)
    };
    h_flex()
        .h(px(21.))
        .items_center()
        .gap_1()
        .px_1p5()
        .rounded(px(4.))
        .border_1()
        .border_color(cx.theme().border)
        .max_w_full()
        .min_w_0()
        .overflow_hidden()
        .child(icon)
        .child(
            div()
                .min_w_0()
                .truncate()
                .text_size(CAPTION)
                .child(app.to_owned()),
        )
}

/// Longest list a hover tooltip shows before it says how many are left.
const TOOLTIP_ITEMS: usize = 40;

/// A hover tooltip listing `items` one per line, wrapped to a readable width,
/// so a long list never runs off the window as a single line.
pub fn list_tooltip(items: Vec<String>) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    move |window, cx| {
        let items = items.clone();
        Tooltip::element(move |_, cx| {
            let more = items.len().saturating_sub(TOOLTIP_ITEMS);
            v_flex()
                .max_w(px(360.))
                .gap_0p5()
                .py_0p5()
                .children(items.iter().take(TOOLTIP_ITEMS).map(|item| {
                    div()
                        .whitespace_normal()
                        .text_size(CAPTION)
                        .child(item.clone())
                }))
                .when(more > 0, |list| {
                    list.child(
                        div()
                            .text_size(CAPTION)
                            .text_color(cx.theme().muted_foreground)
                            .child(crate::i18n::common::tooltip_more(more)),
                    )
                })
        })
        .build(window, cx)
    }
}

/// Compact single-line overflow pill (`… +N`) with full hover tooltip so table rows
/// always maintain identical uniform height regardless of how many items a rule has.
fn ellipsis_overflow_badge(
    id: SharedString,
    hidden: usize,
    items: Vec<String>,
    cx: &App,
) -> Stateful<Div> {
    let theme = cx.theme();
    h_flex()
        .id(id)
        .h(px(21.))
        .items_center()
        .flex_shrink_0()
        .px_1p5()
        .rounded(px(4.))
        .bg(theme.muted.opacity(0.75))
        .border_1()
        .border_color(theme.border)
        .text_size(BADGE_TEXT)
        .text_color(theme.muted_foreground)
        .tooltip(list_tooltip(items))
        .child(format!("… +{hidden}"))
}

/// A chip cuts long text off; hovering it shows the whole of it.
fn hover_full(id: &SharedString, text: String, chip: Div) -> Stateful<Div> {
    div()
        .id(SharedString::from(format!("{id}-first")))
        .min_w_0()
        .tooltip(list_tooltip(vec![text]))
        .child(chip)
}

/// Single-line non-wrapping application chips for uniform-height table rows:
/// displays the first application (with its real Windows `.exe` icon) plus `… +N`
/// with a full hover tooltip listing every application in the rule.
pub fn app_chip_single_line(id: impl Into<SharedString>, items: &[String], cx: &App) -> Div {
    let id: SharedString = id.into();
    let mut row = h_flex()
        .min_w_0()
        .max_w_full()
        .gap_1()
        .items_center()
        .overflow_hidden();
    if let Some(first) = items.first() {
        row = row.child(hover_full(&id, first.clone(), app_chip(first, cx)));
    }
    let hidden = overflow_count(items.len(), 1);
    if hidden > 0 {
        row = row.child(ellipsis_overflow_badge(id, hidden, items.to_vec(), cx));
    }
    row
}

/// Single-line non-wrapping host chips for uniform-height table rows:
/// displays the first host pattern plus `… +N` with a full hover tooltip.
pub fn host_chip_single_line(id: impl Into<SharedString>, items: &[HostItem], cx: &App) -> Div {
    let id: SharedString = id.into();
    let mut row = h_flex()
        .min_w_0()
        .max_w_full()
        .gap_1()
        .items_center()
        .overflow_hidden();
    if let Some(first) = items.first() {
        row = row.child(hover_full(&id, first.text.clone(), host_chip(first, cx)));
    }
    let hidden = overflow_count(items.len(), 1);
    if hidden > 0 {
        let all = items.iter().map(|h| h.text.clone()).collect();
        row = row.child(ellipsis_overflow_badge(id, hidden, all, cx));
    }
    row
}

/// Up to `limit` application chips (with native executable icons when available) plus "+N" fold.
pub fn app_chip_list(items: &[String], limit: usize, cx: &App) -> Div {
    let mut row = h_flex()
        .min_w_0()
        .max_w_full()
        .gap_1()
        .flex_wrap()
        .items_center();
    for item in items.iter().take(limit) {
        row = row.child(app_chip(item, cx));
    }
    let hidden = overflow_count(items.len(), limit);
    if hidden > 0 {
        row = row.child(
            div()
                .flex_shrink_0()
                .text_size(CAPTION)
                .text_color(cx.theme().muted_foreground)
                .child(overflow_label(hidden)),
        );
    }
    row
}

/// Up to `limit` text chips plus the muted "+N" fold.
pub fn text_chip_list(items: &[String], limit: usize, cx: &App) -> Div {
    let mut row = h_flex()
        .min_w_0()
        .max_w_full()
        .gap_1()
        .flex_wrap()
        .items_center();
    for item in items.iter().take(limit) {
        row = row.child(text_chip(item.clone(), cx));
    }
    let hidden = overflow_count(items.len(), limit);
    if hidden > 0 {
        row = row.child(
            div()
                .flex_shrink_0()
                .text_size(CAPTION)
                .text_color(cx.theme().muted_foreground)
                .child(overflow_label(hidden)),
        );
    }
    row
}

/// Up to `limit` chips followed by a muted "+N" marker for the rest.
pub fn chip_list(items: &[HostItem], limit: usize, cx: &App) -> Div {
    let mut row = h_flex().gap_1().flex_wrap().items_center();
    for item in items.iter().take(limit) {
        row = row.child(host_chip(item, cx));
    }
    let hidden = overflow_count(items.len(), limit);
    if hidden > 0 {
        row = row.child(
            div()
                .text_size(CAPTION)
                .text_color(cx.theme().muted_foreground)
                .child(overflow_label(hidden)),
        );
    }
    row
}

#[cfg(test)]
mod tests {
    use super::{host_prefix, overflow_count, overflow_label};
    use crate::ui::views::rules::HostKind;

    #[test]
    fn every_host_kind_has_a_prefix() {
        for kind in [
            HostKind::Domain,
            HostKind::Suffix,
            HostKind::Keyword,
            HostKind::Ip,
            HostKind::Cidr,
            HostKind::Range,
            HostKind::Wildcard,
        ] {
            assert!(!host_prefix(kind).is_empty());
        }
        assert_eq!(host_prefix(HostKind::Domain), "域");
        assert_eq!(host_prefix(HostKind::Wildcard), "配");
    }

    #[test]
    fn overflow_counts_and_labels() {
        assert_eq!(overflow_count(3, 5), 0);
        assert_eq!(overflow_count(8, 2), 6);
        assert_eq!(overflow_count(0, 0), 0);
        assert_eq!(overflow_label(6), "+6");
    }
}
