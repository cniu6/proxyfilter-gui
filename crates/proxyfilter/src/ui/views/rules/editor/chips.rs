//! Chips previews and per-field error annotation shared by the condition
//! sections. An invalid token is danger-colored AND gets a text reason —
//! color alone never carries the error.
use crate::i18n::rules::editor as tr;
use crate::ui::tokens::CAPTION;
use crate::ui::{
    components::hint,
    fields::Field,
    rule_draft::{split_terms, term_issue, RuleDraft, Slot, TermKind},
};
use gpui_kit::component::{h_flex, input::Input, theme::ActiveTheme, v_flex, IconName, Sizable};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

/// One preview chip: plain text, optional kind prefix, optional rejection.
pub(super) struct Chip {
    pub text: String,
    pub prefix: Option<&'static str>,
    pub invalid: Option<String>,
}

/// Split a `;` field and validate every term for the live preview.
pub(super) fn term_chips(raw: &str, kind: TermKind) -> Result<Vec<Chip>, String> {
    split_terms(raw).map_err(|error| error.text()).map(|terms| {
        terms
            .iter()
            .map(|term| Chip {
                text: term.clone(),
                prefix: None,
                invalid: term_issue(kind, term),
            })
            .collect()
    })
}

/// Label-on-top input matching `Field::render`; the caller appends chips
/// and hints inside the same column.
pub(super) fn field_shell(label: &'static str, field: &Field, cx: &App) -> Div {
    v_flex()
        .flex_1()
        .min_w_0()
        .gap_1()
        .child(hint(label, cx))
        .child(Input::new(&field.entity()).small().aria_label(label))
}

/// Attach the last-save error for `slot` right under its input.
pub(super) fn annotate(panel: Div, draft: &RuleDraft, slot: Slot, cx: &App) -> Div {
    panel.when_some(draft.issue_at(slot), |panel, reason| {
        panel.child(
            h_flex()
                .items_center()
                .gap_1()
                .child(IconName::CircleAlert)
                .child(hint(tr::last_save(reason), cx).text_color(cx.theme().danger)),
        )
    })
}

fn chip_view(chip: &Chip, cx: &App) -> Div {
    let theme = cx.theme();
    let invalid = chip.invalid.is_some();
    let mut view = h_flex()
        .items_center()
        .gap_1()
        .px_1p5()
        .py_0p5()
        .rounded(px(6.))
        .border_1()
        .border_color(if invalid { theme.danger } else { theme.border })
        .flex_shrink_0();
    if let Some(prefix) = chip.prefix {
        view = view.child(
            div()
                .text_size(CAPTION)
                .text_color(theme.muted_foreground)
                .child(prefix),
        );
    }
    view.child(
        div()
            .text_size(CAPTION)
            .text_color(if invalid {
                theme.danger
            } else {
                theme.foreground
            })
            .child(chip.text.clone()),
    )
}

/// Up to `limit` chips plus a muted "+N" fold, matching `widgets::chips`.
pub(super) fn chip_row(chips: &[Chip], limit: usize, cx: &App) -> Div {
    let mut row = h_flex().gap_1().flex_wrap().items_center();
    for chip in chips.iter().take(limit) {
        row = row.child(chip_view(chip, cx));
    }
    let hidden = chips.len().saturating_sub(limit);
    if hidden > 0 {
        row = row.child(
            div()
                .text_size(CAPTION)
                .text_color(cx.theme().muted_foreground)
                .child(format!("+{hidden}")),
        );
    }
    row
}

/// One danger line per invalid token so the reason sits next to the chips.
pub(super) fn reason_lines(chips: &[Chip], cx: &App) -> Vec<Div> {
    chips
        .iter()
        .filter(|chip| chip.invalid.is_some())
        .map(|chip| {
            hint(
                tr::chip_label(&chip.text, chip.invalid.as_deref().unwrap_or_default()),
                cx,
            )
            .text_color(cx.theme().danger)
        })
        .collect()
}

/// The field's parse-level failure (unclosed quote, empty term) shown in
/// place of chips; submit would fail the same way.
pub(super) fn parse_error(message: &str, cx: &App) -> Div {
    h_flex()
        .items_center()
        .gap_1()
        .child(IconName::CircleAlert)
        .child(hint(message.to_owned(), cx).text_color(cx.theme().danger))
}
