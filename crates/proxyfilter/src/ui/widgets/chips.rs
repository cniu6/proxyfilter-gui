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

/// What a program condition reads its icon from. A wildcard names no one
/// program, so it gets the plain fallback.
pub fn term_icon(term: &str) -> (&str, &str) {
    if term.contains(['*', '?']) {
        ("", "")
    } else {
        (term, term)
    }
}

/// A condition's file name and, when it is written as a path, the folder that
/// holds the file: that is what tells two files of one name apart in a narrow
/// chip. Anything else is shown as written.
pub fn short_term(term: &str) -> (&str, Option<&str>) {
    let Some(cut) = term.rfind(['\\', '/']) else {
        return (term, None);
    };
    let name = &term[cut + 1..];
    if name.is_empty() || name.contains(['*', '?']) {
        return (term, None);
    }
    let folder = term[..cut]
        .rsplit(['\\', '/'])
        .next()
        .filter(|folder| !folder.is_empty());
    (name, folder)
}

/// The words of a program chip: the file name, then its folder in grey.
pub fn term_label(term: &str, cx: &App) -> Div {
    let (name, folder) = short_term(term);
    h_flex()
        .min_w_0()
        .gap_1()
        .text_size(CAPTION)
        .child(
            div()
                .flex_shrink_0()
                .max_w_full()
                .truncate()
                .child(name.to_owned()),
        )
        .children(folder.map(|folder| {
            div()
                .min_w_0()
                .truncate()
                .text_color(cx.theme().muted_foreground)
                .child(folder.to_owned())
        }))
}

/// Single bordered app chip that embeds the real native `.exe` icon when
/// resolved, or a crisp themed fallback badge for wildcards/uninstalled apps.
pub fn app_chip(app: &str, cx: &App) -> Div {
    let (path, name) = term_icon(app);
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
        .child(app_icons::app_icon(path, name, 13., cx))
        .child(term_label(app, cx))
}

/// Longest list a hover tooltip shows before it says how many are left.
pub const TOOLTIP_ITEMS: usize = 40;

/// A hover tooltip listing `items` one per line under an optional `header`,
/// wrapped to a readable width, so a long list never runs off the window as a
/// single line.
fn capped_tooltip<T: Clone + 'static>(
    header: Option<String>,
    items: Vec<T>,
    cap: usize,
    line: fn(&T, &App) -> AnyElement,
) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    move |window, cx| {
        let header = header.clone();
        let items = items.clone();
        Tooltip::element(move |_, cx| {
            let more = items.len().saturating_sub(cap);
            v_flex()
                .max_w(px(360.))
                .gap_0p5()
                .py_0p5()
                .children(header.clone().map(|header| div().child(header)))
                .children(items.iter().take(cap).map(|item| line(item, cx)))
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

fn text_line(item: &SharedString, _: &App) -> AnyElement {
    div()
        .whitespace_normal()
        .text_size(CAPTION)
        .child(item.clone())
        .into_any_element()
}

fn list_tooltip(items: Vec<String>) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let items: Vec<SharedString> = items.into_iter().map(SharedString::from).collect();
    capped_tooltip(None, items, TOOLTIP_ITEMS, text_line)
}

/// One program in a hover list: where its icon comes from and what to call it.
#[derive(Clone)]
pub struct ProgramLine {
    pub path: String,
    pub name: String,
    pub label: String,
}

impl ProgramLine {
    /// A rule's program condition, shown whole.
    pub fn term(term: &str) -> Self {
        let (path, name) = term_icon(term);
        Self {
            path: path.to_owned(),
            name: name.to_owned(),
            label: term.to_owned(),
        }
    }
}

fn program_line(item: &ProgramLine, cx: &App) -> AnyElement {
    h_flex()
        .gap_1p5()
        .items_center()
        .min_w_0()
        .child(app_icons::app_icon(&item.path, &item.name, 14., cx))
        .child(
            div()
                .min_w_0()
                .whitespace_normal()
                .text_size(CAPTION)
                .child(item.label.clone()),
        )
        .into_any_element()
}

/// A hover list of programs, each with its icon.
pub fn program_tooltip(
    header: Option<String>,
    programs: Vec<ProgramLine>,
    cap: usize,
) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    capped_tooltip(header, programs, cap, program_line)
}

/// A hover list of a rule's program conditions.
pub fn term_tooltip(terms: &[String]) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let programs = terms.iter().map(|term| ProgramLine::term(term)).collect();
    program_tooltip(None, programs, TOOLTIP_ITEMS)
}

/// Compact single-line overflow pill (`… +N`) with full hover tooltip so table rows
/// always maintain identical uniform height regardless of how many items a rule has.
fn ellipsis_overflow_badge(
    id: SharedString,
    hidden: usize,
    tooltip: impl Fn(&mut Window, &mut App) -> AnyView + 'static,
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
        .tooltip(tooltip)
        .child(format!("… +{hidden}"))
}

/// A chip cuts long text off; hovering it shows the whole of it.
fn hover_full(
    id: &SharedString,
    tooltip: impl Fn(&mut Window, &mut App) -> AnyView + 'static,
    chip: Div,
) -> Stateful<Div> {
    div()
        .id(SharedString::from(format!("{id}-first")))
        .min_w_0()
        .tooltip(tooltip)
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
        let tooltip = term_tooltip(std::slice::from_ref(first));
        row = row.child(hover_full(&id, tooltip, app_chip(first, cx)));
    }
    let hidden = overflow_count(items.len(), 1);
    if hidden > 0 {
        let tooltip = term_tooltip(items);
        row = row.child(ellipsis_overflow_badge(id, hidden, tooltip, cx));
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
        let tooltip = list_tooltip(vec![first.text.clone()]);
        row = row.child(hover_full(&id, tooltip, host_chip(first, cx)));
    }
    let hidden = overflow_count(items.len(), 1);
    if hidden > 0 {
        let all = items.iter().map(|h| h.text.clone()).collect();
        row = row.child(ellipsis_overflow_badge(id, hidden, list_tooltip(all), cx));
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
    for (ix, item) in items.iter().take(limit).enumerate() {
        row = row.child(
            div()
                .id(("app-chip", ix))
                .min_w_0()
                .max_w_full()
                .tooltip(term_tooltip(std::slice::from_ref(item)))
                .child(app_chip(item, cx)),
        );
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
    fn a_path_condition_keeps_its_folder_and_name() {
        use super::short_term;
        assert_eq!(short_term("Devin.exe"), ("Devin.exe", None));
        assert_eq!(
            short_term(r"C:\Apps\Devin\bin\devin.exe"),
            ("devin.exe", Some("bin"))
        );
        assert_eq!(short_term("/usr/bin/curl"), ("curl", Some("bin")));
        assert_eq!(short_term(r"C:\Games\*"), (r"C:\Games\*", None));
    }

    #[test]
    fn overflow_counts_and_labels() {
        assert_eq!(overflow_count(3, 5), 0);
        assert_eq!(overflow_count(8, 2), 6);
        assert_eq!(overflow_count(0, 0), 0);
        assert_eq!(overflow_label(6), "+6");
    }
}
