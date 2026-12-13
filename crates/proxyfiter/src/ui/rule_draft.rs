//! Draft conversion. Preparation never touches the published policy or the disk.
mod action;
mod build;
mod draft;
mod hosts;
mod seed;
mod terms;
mod validation;

use super::{NavTab, ProxyFiterApp};
pub(super) use action::{default_udp_kind, udp_node_ok, ActionPick};
pub(super) use draft::{ActionDraft, PlaceChoice, RuleDraft};
use gpui_kit::*;
pub(super) use hosts::{preview as host_preview, HostTarget};
use proxyfiter_core::{RoutingRule, RuleAction};
#[cfg(test)]
pub(super) use seed::rule_from_seed;
pub(super) use seed::RuleSeed;
pub(super) use terms::{append_terms, join_terms, split_terms};
pub(super) use validation::{term_issue, Slot, TermKind};

impl ProxyFiterApp {
    pub(super) fn begin_rule(
        &mut self,
        source: Option<RoutingRule>,
        process: String,
        action: RuleAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.navigate(NavTab::Rules);
        if self.rule.is_some() {
            self.error("已有未完成的规则，请先保存或放弃编辑");
        } else {
            self.rule = Some(RuleDraft::build(source, process, action, window, cx));
            self.open_rule_editor();
        }
        cx.notify();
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
        if self.rule.is_some() {
            self.error("已有未完成的规则，请先保存或放弃编辑");
        } else {
            self.rule = Some(RuleDraft::build_seeded(seed, window, cx));
            self.open_rule_editor();
        }
        cx.notify();
    }

    pub(super) fn save_rule(&mut self, cx: &App) {
        let (saved, cfg) = {
            let Some(draft) = &mut self.rule else {
                return;
            };
            let mut cfg = self.core.config.read().clone();
            let selected = self.rule_screen.selected_id().map(str::to_owned);
            match draft.prepare(&mut cfg, selected.as_deref(), cx) {
                Err(issue) => {
                    let message = issue.text.clone();
                    draft.issue = Some(issue);
                    return self.error(message);
                }
                Ok(id) => (id, cfg),
            }
        };
        if self.apply(cfg, "已保存分流设置，新连接将使用更新后的规则。") {
            if let Some(id) = saved {
                self.reveal_saved_rule(&id);
            }
            self.close_rule_editor();
        } else if let Some(draft) = &mut self.rule {
            draft.issue = Some(Slot::Save.issue("保存失败，已保留草稿。请查看页面提示后重试。"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::draft::PlaceChoice;
    use proxyfiter_core::Place;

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
