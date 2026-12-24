//! Review list shown after importing a foreign file: what was skipped and what
//! was converted approximately, by rule number and name, before anything is
//! applied. Text comes from the user's own file and stays in this window.

use crate::i18n::profiles as tr;
use crate::problem::Problem;
use crate::ui::widgets::prose::prose;
use crate::ui::{tokens, ProxyFilterApp};
use gpui_kit::component::{
    scroll::ScrollableElement, theme::ActiveTheme, v_flex, Icon, IconName, Sizable,
};
use gpui_kit::*;
use proxyfilter_core::issue::Issue;
use proxyfilter_core::ImportNote;

fn reason(issue: Issue) -> String {
    Problem::from_error(&anyhow::Error::new(issue)).to_string()
}

/// Whether the note means something was not imported at all.
fn skipped(note: &ImportNote) -> bool {
    matches!(
        note,
        ImportNote::RuleSkipped { .. }
            | ImportNote::RuleWouldWiden { .. }
            | ImportNote::ProxySkipped { .. }
            | ImportNote::EntrySkipped { .. }
    )
}

/// One localized line per note. Proxy option notes are merged by the caller.
pub(super) fn line(note: &ImportNote) -> Option<String> {
    Some(match note {
        ImportNote::GlobalOptionsSkipped => tr::note_global_options().to_owned(),
        ImportNote::ProxyOptionsIgnored { .. } => return None,
        ImportNote::ProxySkipped { proxy, issue } => tr::note_proxy_skipped(proxy, reason(*issue)),
        ImportNote::ProxyMerged { proxy, into } => tr::note_proxy_merged(proxy, into),
        ImportNote::RuleSkipped { rule, name, issue } => {
            tr::note_rule_skipped(rule, name, reason(*issue))
        }
        ImportNote::RuleWouldWiden { rule, name } => tr::note_rule_widen(rule, name),
        ImportNote::EntrySkipped { rule, name, entry } => tr::note_entry_skipped(rule, name, entry),
        ImportNote::SuffixAddsApex { rule, name, domain } => {
            tr::note_suffix_apex(rule, name, domain)
        }
        ImportNote::AdapterBound {
            rule,
            name,
            adapter,
        } => tr::note_adapter(rule, name, adapter),
        ImportNote::AdapterFallback { rule, name } => tr::note_adapter_fallback(rule, name),
        ImportNote::AfterCatchAll { rule, name } => tr::note_after_catch_all(rule, name),
        ImportNote::CatchAllAsDefault { rule, name } => tr::note_catch_all_default(rule, name),
        ImportNote::DefaultMissing => tr::note_default_missing().to_owned(),
    })
}

/// All lines in file order, with ignored proxy options collapsed into one.
pub(super) fn lines(notes: &[ImportNote]) -> Vec<String> {
    let options: Vec<String> = notes
        .iter()
        .filter_map(|n| match n {
            ImportNote::ProxyOptionsIgnored { proxy } => Some(proxy.to_string()),
            _ => None,
        })
        .collect();
    let mut out: Vec<String> = notes.iter().filter_map(line).collect();
    if !options.is_empty() {
        out.insert(
            usize::from(notes.first() == Some(&ImportNote::GlobalOptionsSkipped)),
            tr::note_proxy_options(options.join(", ")),
        );
    }
    out
}

pub(super) fn render(notes: &[ImportNote], cx: &Context<ProxyFilterApp>) -> Option<Div> {
    if notes.is_empty() {
        return None;
    }
    let theme = cx.theme();
    let not_imported = notes.iter().filter(|n| skipped(n)).count();
    let changed = notes.len() - not_imported;
    let rows = lines(notes)
        .into_iter()
        .map(|text| div().text_size(tokens::CAPTION).child(prose(text)));
    Some(
        v_flex()
            .gap_1()
            .px_2p5()
            .py_1p5()
            .rounded(px(6.))
            .border_1()
            .border_color(theme.warning)
            .child(
                h_flex_row()
                    .text_size(tokens::CAPTION)
                    .text_color(theme.warning)
                    .child(Icon::new(IconName::TriangleAlert).with_size(px(14.)))
                    .child(prose(tr::import_report(not_imported, changed))),
            )
            .child(
                div()
                    .id("profile-import-report")
                    .max_h(px(132.))
                    .overflow_y_scrollbar()
                    .child(
                        v_flex()
                            .gap_0p5()
                            .text_color(theme.muted_foreground)
                            .children(rows),
                    ),
            ),
    )
}

fn h_flex_row() -> Div {
    div().flex().flex_row().items_center().gap_2()
}
