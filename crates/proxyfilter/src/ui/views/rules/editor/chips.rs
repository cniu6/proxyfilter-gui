//! Chips previews and per-field error annotation shared by the condition
//! sections. An invalid token is danger-colored AND gets a text reason —
//! color alone never carries the error.
use crate::i18n::rules::{self as rules_tr, editor as tr};
use crate::ui::app_icons;
use crate::ui::tokens::CAPTION;
use crate::ui::widgets::chips as shared;
use crate::ui::{
    components::hint,
    fields::Field,
    rule_draft::{split_terms, term_issue, RuleDraft, Slot, TermKind},
    ProxyFilterApp,
};
use gpui_kit::component::{h_flex, theme::ActiveTheme, v_flex, Icon, IconName, Sizable};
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
        .child(crate::ui::widgets::control::input(&field.entity(), label))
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

/// Application chips with real extracted `.exe` icons and a one-click `×`
/// button to remove each selected app directly from `draft.apps`.
pub(super) fn app_chip_row(chips: &[Chip], limit: usize, cx: &Context<ProxyFilterApp>) -> Div {
    let theme = cx.theme().clone();
    let mut row = h_flex().gap_1p5().flex_wrap().items_center();
    for (idx, chip) in chips.iter().take(limit).enumerate() {
        let invalid = chip.invalid.is_some();
        let (path, name) = shared::term_icon(&chip.text);
        let icon = app_icons::app_icon(path, name, 14., cx);
        let target = chip.text.clone();
        row = row.child(
            h_flex()
                .h(px(24.))
                .items_center()
                .gap_1p5()
                .pl_1p5()
                .pr_1()
                .rounded(px(6.))
                .bg(theme.secondary.opacity(0.75))
                .border_1()
                .border_color(if invalid { theme.danger } else { theme.border })
                .flex_shrink_0()
                .child(icon)
                .child(
                    div()
                        .id(("app-chip-name", idx))
                        .text_color(if invalid {
                            theme.danger
                        } else {
                            theme.foreground
                        })
                        .tooltip(shared::term_tooltip(std::slice::from_ref(&chip.text)))
                        .child(shared::term_label(&chip.text, cx)),
                )
                .child(
                    div()
                        .id(("app-chip-rm", idx))
                        .w(px(16.))
                        .h(px(16.))
                        .rounded(px(4.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .hover(|s| s.bg(theme.muted))
                        .tooltip(move |window, cx| {
                            gpui_kit::component::tooltip::Tooltip::new(rules_tr::proc_remove_chip())
                                .build(window, cx)
                        })
                        .on_click(cx.listener(move |this, _, window, cx| {
                            if let Some(draft) = &this.rule {
                                draft.apps.remove_term(&target, window, cx);
                            }
                            cx.notify();
                        }))
                        .child(
                            Icon::new(IconName::Close)
                                .with_size(px(10.))
                                .text_color(theme.muted_foreground),
                        ),
                ),
        );
    }
    let hidden = chips.len().saturating_sub(limit);
    if hidden > 0 {
        let folded: Vec<String> = chips.iter().skip(limit).map(|c| c.text.clone()).collect();
        row = row.child(
            div()
                .id("app-chip-more")
                .text_size(CAPTION)
                .text_color(theme.muted_foreground)
                .tooltip(shared::term_tooltip(&folded))
                .child(format!("+{hidden}")),
        );
    }
    row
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
