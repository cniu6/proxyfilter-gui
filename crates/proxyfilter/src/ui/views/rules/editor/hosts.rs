//! ③ 目标主机: one merged field for domains and addresses. The save path
//! splits tokens into `domains`/`cidrs`; a legacy AND rule keeps its
//! semantics until the user explicitly accepts 「任一匹配」.
use super::super::proc_modal::{ProcModalTarget, Source};
use super::{chips, plan};
use crate::i18n::rules::{editor as tr, pickers as ptr};
use crate::ui::tokens::CAPTION;
use crate::ui::widgets::control::ControlExt;
use crate::ui::widgets::prose::prose;
use crate::ui::{
    components::{hint, section_header},
    rule_draft::{host_preview, term_issue, HostTarget, RuleDraft, Slot, TermKind},
    views::rules::classify_host,
    widgets::chips::host_prefix,
    ProxyFilterApp,
};
use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::{button::Button, h_flex, theme::ActiveTheme, v_flex, IconName};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

const CHIP_LIMIT: usize = 24;

fn host_chips(raw: &str) -> Result<Vec<chips::Chip>, String> {
    host_preview(raw)
        .map_err(|error| error.text())
        .map(|tokens| {
            tokens
                .into_iter()
                .map(|token| {
                    let kind = match token.target {
                        HostTarget::Domain => TermKind::HostDomain,
                        HostTarget::Address => TermKind::HostAddress,
                    };
                    chips::Chip {
                        prefix: Some(host_prefix(classify_host(&token.text))),
                        // The classifier's trap check wins; core validation adds
                        // the real domain/address rejection reason otherwise.
                        invalid: token
                            .invalid
                            .map(|error| error.text())
                            .or_else(|| term_issue(kind, &token.text)),
                        text: token.text,
                    }
                })
                .collect()
        })
}

/// Legacy AND rules (both lists set, `match_any_host=false`) get an explicit
/// warning and a button; nothing changes semantics silently.
fn legacy_and_bar(draft: &RuleDraft, cx: &Context<ProxyFilterApp>) -> Option<Div> {
    if !draft.legacy_and_pending {
        return None;
    }
    let theme = cx.theme();
    let mut bar = v_flex()
        .gap_1()
        .p_2()
        .rounded(px(6.))
        .border_1()
        .border_color(theme.warning.opacity(0.6));
    if draft.legacy_and_accepted {
        bar = bar.child(hint(tr::match_any_done(), cx));
    } else {
        bar = bar
            .child(
                h_flex()
                    .items_center()
                    .gap_1()
                    .child(IconName::CircleAlert)
                    .child(
                        div()
                            .text_size(CAPTION)
                            .text_color(theme.warning)
                            .child(prose(tr::host_match_all_hint())),
                    ),
            )
            .child(
                h_flex().child(
                    Button::new("hosts-match-any")
                        .text_label(tr::match_any_mode())
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Some(d) = &mut this.rule {
                                d.legacy_and_accepted = true;
                            }
                            cx.notify();
                        })),
                ),
            );
    }
    Some(bar)
}

pub(super) fn render(
    _app: &ProxyFilterApp,
    draft: &RuleDraft,
    cx: &Context<ProxyFilterApp>,
) -> Div {
    let (title, subtitle) = plan::heading(plan::Section::Hosts, draft.is_default);
    v_flex()
        .gap_2()
        .child(section_header(title, subtitle, None, cx))
        .child(fields(draft, cx))
}

/// The field, its chips and its checks, without the section heading: the
/// whole editor adds one, the list's details already say which line this is.
pub(in crate::ui::views::rules) fn fields(draft: &RuleDraft, cx: &Context<ProxyFilterApp>) -> Div {
    let raw = draft.hosts.text(cx);
    let picker_buttons = h_flex()
        .gap_1p5()
        .items_center()
        .flex_wrap()
        .child(
            Button::new("hosts-pick-recent")
                .icon(AssetIcon::Activity)
                .text_label(ptr::recent())
                .on_click(cx.listener(|this, _, window, cx| {
                    this.open_program_picker(
                        ProcModalTarget::DraftHosts,
                        Source::Recent,
                        Vec::new(),
                        window,
                        cx,
                    );
                })),
        )
        .child(
            Button::new("hosts-pick-system")
                .icon(AssetIcon::Network)
                .text_label(ptr::system_connections())
                .on_click(cx.listener(|this, _, window, cx| {
                    this.open_program_picker(
                        ProcModalTarget::DraftHosts,
                        Source::Connections,
                        Vec::new(),
                        window,
                        cx,
                    );
                })),
        );
    let mut body = v_flex()
        .gap_1()
        .child(chips::field_shell(tr::target_host(), &draft.hosts, cx))
        .child(picker_buttons);
    match host_chips(&raw) {
        Ok(list) if list.is_empty() => {
            body = body.child(hint(tr::any_host_hint(), cx));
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
    v_flex()
        .gap_2()
        .child(chips::annotate(body, draft, Slot::Hosts, cx))
        .when_some(legacy_and_bar(draft, cx), |panel, bar| panel.child(bar))
}
