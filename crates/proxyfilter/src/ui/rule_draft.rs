//! Draft conversion. Preparation never touches the published policy or the disk.
mod action;
mod build;
mod draft;
mod hosts;
mod seed;
mod terms;
mod validation;

use super::{NavTab, ProxyFilterApp};
use crate::i18n::rule_editor as tr;
pub(super) use action::{default_udp_kind, udp_fit, udp_node_ok, ActionPick, UdpFit, UdpNic};
pub(super) use draft::{ActionDraft, PlaceChoice, RuleDraft};
use gpui_kit::*;
pub(super) use hosts::{preview as host_preview, HostTarget};
use proxyfilter_core::{RoutingRule, RuleAction};
#[cfg(test)]
pub(super) use seed::rule_from_seed;
pub(super) use seed::RuleSeed;
pub(super) use terms::{append_terms, join_terms, remove_term, split_terms};
pub(super) use validation::{term_issue, Slot, TermKind};

impl ProxyFilterApp {
    pub(super) fn begin_rule(
        &mut self,
        source: Option<RoutingRule>,
        process: String,
        action: RuleAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.navigate(NavTab::Rules);
        let opened = if !self.give_up_untouched_rule(cx) {
            self.error(tr::draft_exists());
            false
        } else {
            self.rule = Some(RuleDraft::build(source, process, action, window, cx));
            self.open_rule_editor();
            true
        };
        cx.notify();
        opened
    }

    /// Picker rows and templates open a pre-filled draft through the same
    /// lifecycle as `begin_rule`; nothing is saved until the user submits.
    pub(super) fn begin_rule_seed(
        &mut self,
        seed: RuleSeed,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.navigate(NavTab::Rules);
        if !self.give_up_untouched_rule(cx) {
            self.error(tr::draft_exists());
        } else {
            self.rule = Some(RuleDraft::build_seeded(seed, window, cx));
            self.open_rule_editor();
        }
        cx.notify();
    }

    /// Edit one condition of a saved rule where its details show. The draft,
    /// its checks and its save are the editor's own.
    pub(super) fn edit_rule_inline(
        &mut self,
        id: &str,
        open: fn(&mut crate::ui::views::rules::InlineFields),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let same = self.rule_screen.inline.is_some()
            && self
                .rule
                .as_ref()
                .is_some_and(|draft| draft.original_id() == Some(id));
        if !same {
            if !self.give_up_untouched_rule(cx) {
                return;
            }
            let rule = self
                .core
                .config
                .read()
                .rules
                .iter()
                .find(|rule| rule.id == id)
                .cloned();
            let Some(rule) = rule else {
                return;
            };
            let action = rule.action.clone();
            self.rule = Some(RuleDraft::build(
                Some(rule),
                String::new(),
                action,
                window,
                cx,
            ));
            self.begin_inline_edit();
        }
        if let Some(fields) = &mut self.rule_screen.inline {
            open(fields);
        }
        cx.notify();
    }

    pub(super) fn save_rule(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let frame = self.frame();
        if !self.allows(frame) {
            return;
        }
        let (saved, cfg) = {
            let Some(draft) = &mut self.rule else {
                return;
            };
            let mut cfg = self.core.config.read().clone();
            let selected = self.rule_screen.selected_id().map(str::to_owned);
            match draft.prepare(&mut cfg, selected.as_deref(), cx) {
                Err(issue) => {
                    let message = issue.text();
                    draft.issue = Some(issue);
                    return self.error(message);
                }
                Ok(id) => (id, cfg),
            }
        };
        self.apply_async(frame, cfg, tr::saved(), window, cx, move |app, ok, cx| {
            if ok {
                if let Some(id) = saved {
                    app.reveal_saved_rule(&id, cx);
                } else {
                    app.reveal_saved_rule(proxyfilter_core::DEFAULT_RULE_ID, cx);
                }
                app.close_rule_editor();
            } else if let Some(draft) = &mut app.rule {
                draft.issue = Some(Slot::Save.issue(tr::save_failed));
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::draft::PlaceChoice;
    use proxyfilter_core::Place;

    #[test]
    fn place_choice_maps_to_insert_positions() {
        assert!(matches!(PlaceChoice::Top.resolve(None), Place::Top));
        assert!(matches!(PlaceChoice::Bottom.resolve(None), Place::Bottom));
        assert!(matches!(
            PlaceChoice::AfterSelected.resolve(Some("r1")),
            Place::After("r1")
        ));
        assert!(matches!(
            PlaceChoice::AfterSelected.resolve(None),
            Place::Top
        ));
        assert!(matches!(
            PlaceChoice::After("r2".into()).resolve(None),
            Place::After("r2")
        ));
    }
}
