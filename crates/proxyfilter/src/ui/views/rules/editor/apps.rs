//! ② 应用程序: one `;`-separated field plus the live chips preview and the
//! program picker that appends file names to the draft.
use super::super::proc_modal::ProcModalTarget;
use super::super::processes;
use super::{chips, plan};
use crate::i18n::rules::editor as tr;
use crate::ui::{
    components::{hint, section_header},
    rule_draft::{RuleDraft, Slot, TermKind},
    ProxyFilterApp,
};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;

const CHIP_LIMIT: usize = 24;

pub(super) fn render(draft: &RuleDraft, cx: &Context<ProxyFilterApp>) -> Div {
    let (title, subtitle) = plan::heading(plan::Section::Apps, draft.is_default);
    v_flex()
        .gap_2()
        .child(section_header(title, subtitle, None, cx))
        .child(fields(draft, cx))
}

/// The field, its chips and its checks, without the section heading: the
/// whole editor adds one, the list's details already say which line this is.
pub(in crate::ui::views::rules) fn fields(draft: &RuleDraft, cx: &Context<ProxyFilterApp>) -> Div {
    let raw = draft.apps.text(cx);
    let mut body =
        v_flex()
            .gap_1p5()
            .child(chips::field_shell(tr::applications(), &draft.apps, cx));
    match chips::term_chips(&raw, TermKind::App) {
        Ok(list) if list.is_empty() => {
            body = body.child(hint(tr::any_app_hint(), cx));
        }
        Ok(list) => {
            body = body
                .child(chips::app_chip_row(&list, CHIP_LIMIT, cx))
                .children(chips::reason_lines(&list, cx));
        }
        Err(message) => {
            body = body.child(chips::parse_error(&message, cx));
        }
    }
    body = body.child(h_flex().child(processes::open_button(
        ProcModalTarget::DraftApps,
        false,
        cx,
    )));
    chips::annotate(body, draft, Slot::Apps, cx)
}
