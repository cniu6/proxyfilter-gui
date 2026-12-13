//! ② 应用程序: one `;`-separated field plus the live chips preview and the
//! user-triggered process picker that appends filenames to the draft.
use super::super::proc_editor;
use super::super::processes;
use super::{chips, plan};
use crate::ui::{
    components::{hint, section_header},
    rule_draft::{RuleDraft, Slot, TermKind},
    ProxyFiterApp,
};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;

const CHIP_LIMIT: usize = 24;

pub(super) fn render(app: &ProxyFiterApp, draft: &RuleDraft, cx: &Context<ProxyFiterApp>) -> Div {
    let (title, subtitle) = plan::heading(plan::Section::Apps, draft.is_default);
    let raw = draft.apps.text(cx);
    let mut body = v_flex().gap_1().child(chips::field_shell(
        "应用 · 进程名或完整路径",
        &draft.apps,
        cx,
    ));
    match chips::term_chips(&raw, TermKind::App) {
        Ok(list) if list.is_empty() => {
            body = body.child(hint("留空表示任意应用。", cx));
        }
        Ok(list) => {
            body = body
                .child(chips::chip_row(&list, CHIP_LIMIT, cx))
                .children(chips::reason_lines(&list, cx));
        }
        Err(message) => {
            body = body.child(chips::parse_error(&message, cx));
        }
    }
    body = body.child(
        h_flex()
            .items_center()
            .gap_2()
            .flex_wrap()
            .child(processes::read_button(app, cx)),
    );
    if let Some(panel) = proc_editor::editor_panel(app, cx) {
        body = body.child(panel);
    }
    v_flex()
        .gap_2()
        .child(section_header(title, subtitle, None, cx))
        .child(chips::annotate(body, draft, Slot::Apps, cx))
}
