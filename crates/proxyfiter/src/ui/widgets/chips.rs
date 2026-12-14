//! Host-condition chips: a tiny kind prefix plus the pattern text, with a
//! "+N" fold for whatever does not fit.
use crate::ui::views::rules::{HostItem, HostKind};
use gpui_kit::component::{h_flex, theme::ActiveTheme};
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
        .items_center()
        .gap_1()
        .px_1p5()
        .py_0p5()
        .rounded(px(6.))
        .border_1()
        .border_color(cx.theme().border)
        .flex_shrink_0()
        .child(
            div()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(host_prefix(item.kind)),
        )
        .child(div().text_xs().child(item.text.clone()))
}

/// Single bordered chip for plain text values (apps, ports).
pub fn text_chip(text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .text_xs()
        .px_1p5()
        .py_0p5()
        .rounded(px(6.))
        .border_1()
        .border_color(cx.theme().border)
        .flex_shrink_0()
        .child(text.into())
}

/// Up to `limit` text chips plus the muted "+N" fold.
pub fn text_chip_list(items: &[String], limit: usize, cx: &App) -> Div {
    let mut row = h_flex().gap_1().flex_wrap().items_center();
    for item in items.iter().take(limit) {
        row = row.child(text_chip(item.clone(), cx));
    }
    let hidden = overflow_count(items.len(), limit);
    if hidden > 0 {
        row = row.child(
            div()
                .text_xs()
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
                .text_xs()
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
