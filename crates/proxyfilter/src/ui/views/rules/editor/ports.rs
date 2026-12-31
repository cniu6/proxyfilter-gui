//! ④ 目标端口: one `;`-separated field, chips preview and one-tap toggles
//! for the common ports. Toggling rewrites the field text through
//! `InputState::set_value`, which emits no Change event — the click itself
//! triggers the repaint that refreshes the chips.
use super::{chips, plan};
use crate::i18n::rules::editor as tr;
use crate::ui::widgets::control::ControlExt;
use crate::ui::{
    components::{hint, section_header},
    rule_draft::{join_terms, split_terms, RuleDraft, Slot, TermKind},
    ProxyFilterApp,
};
use gpui_kit::component::{
    button::{Button, ButtonVariants},
    h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

const CHIP_LIMIT: usize = 24;
const QUICK_PORTS: [&str; 6] = ["80", "443", "53", "22", "3389", "8080"];

/// Add `port` when absent, remove every exact match otherwise; order kept.
fn toggle_port(terms: &[String], port: &str) -> Vec<String> {
    if terms.iter().any(|term| term == port) {
        terms.iter().filter(|term| *term != port).cloned().collect()
    } else {
        let mut next = terms.to_vec();
        next.push(port.to_owned());
        next
    }
}

fn quick_ports(draft: &RuleDraft, cx: &Context<ProxyFilterApp>) -> Div {
    let raw = draft.ports.text(cx);
    let terms = split_terms(&raw).unwrap_or_default();
    let mut row = h_flex()
        .gap_1()
        .items_center()
        .flex_wrap()
        .child(hint(tr::common_ports(), cx));
    for (i, port) in QUICK_PORTS.iter().enumerate() {
        let active = terms.iter().any(|term| term == port);
        row = row.child(
            Button::new(("quick-port", i))
                .map(|button| if active { button.primary() } else { button })
                .text_label(*port)
                .on_click(cx.listener(move |this, _, window, cx| {
                    if let Some(d) = &mut this.rule {
                        let raw = d.ports.text(cx);
                        if let Ok(terms) = split_terms(&raw) {
                            let text = join_terms(&toggle_port(&terms, port));
                            let entity = d.ports.entity();
                            entity.update(cx, |state, cx| {
                                state.set_value(text, window, cx);
                            });
                        }
                    }
                    cx.notify();
                })),
        );
    }
    row
}

pub(super) fn render(draft: &RuleDraft, cx: &Context<ProxyFilterApp>) -> Div {
    let (title, subtitle) = plan::heading(plan::Section::Ports, draft.is_default);
    v_flex()
        .gap_2()
        .child(section_header(title, subtitle, None, cx))
        .child(fields(draft, cx))
}

/// The field, its chips and its checks, without the section heading: the
/// whole editor adds one, the list's details already say which line this is.
pub(in crate::ui::views::rules) fn fields(draft: &RuleDraft, cx: &Context<ProxyFilterApp>) -> Div {
    let raw = draft.ports.text(cx);
    let mut body = v_flex()
        .gap_1()
        .child(chips::field_shell(tr::target_port(), &draft.ports, cx));
    match chips::term_chips(&raw, TermKind::Port) {
        Ok(list) if list.is_empty() => {
            body = body.child(hint(tr::any_port_hint(), cx));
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
        .child(chips::annotate(body, draft, Slot::Ports, cx))
        .child(quick_ports(draft, cx))
}

#[cfg(test)]
mod tests {
    use super::toggle_port;

    #[test]
    fn quick_port_toggle_adds_once_and_removes_every_match() {
        let terms = vec!["443".to_owned(), "8000-9000".to_owned()];
        assert_eq!(toggle_port(&terms, "80"), ["443", "8000-9000", "80"]);
        assert_eq!(toggle_port(&terms, "443"), ["8000-9000"]);
        let dup = vec!["80".to_owned(), "80".to_owned()];
        assert!(toggle_port(&dup, "80").is_empty());
        // Ranges are not ports: "8080" never matches "8080-8090".
        let range = vec!["8080-8090".to_owned()];
        assert_eq!(toggle_port(&range, "8080").len(), 2);
    }
}
