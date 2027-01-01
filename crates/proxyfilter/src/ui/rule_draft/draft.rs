//! The on-screen draft: GPUI fields plus the pick state the pure layer
//! cannot see. Submitting snapshots everything into `validation::Values`.
use super::action::{ActionPick, ActionSpec, UdpNic};
use super::validation::{Issue, Values};
use crate::i18n::rule_editor as tr;
use crate::ui::fields::Field;
use gpui_kit::component::input::InputEvent;
use gpui_kit::*;
use proxyfilter_core::{NicMissingPolicy, Place, RoutingRule, RuleAction, TransportProtocol};

/// Where a new or cloned rule lands in the evaluation order. Editing an
/// existing rule always keeps its position and never consults this.
#[derive(Debug, Clone, PartialEq)]
pub enum PlaceChoice {
    Top,
    AfterSelected,
    Bottom,
    After(String),
}

impl PlaceChoice {
    pub(super) fn resolve<'a>(&'a self, selected: Option<&'a str>) -> Place<'a> {
        match self {
            Self::Top => Place::Top,
            Self::Bottom => Place::Bottom,
            Self::AfterSelected => selected.map_or(Place::Top, Place::After),
            Self::After(id) => Place::After(id.as_str()),
        }
    }
}

/// Adaptive-group controls; the candidate list doubles as the multi-select
/// node picker, so it lives next to the latency bound and fallback switch.
pub struct AdaptiveDraft {
    pub candidates: Vec<String>,
    pub max_latency: Field,
    pub fallback: bool,
}

/// One action selector (TCP or the optional UDP split). `kind` picks the
/// segmented control; `node`/`adaptive` feed the matching picker.
/// `direct_nic` preserves a loaded `DirectNic` for drafts without a nic
/// picker; the shared nic choice overrides it whenever one exists.
pub struct ActionDraft {
    pub kind: ActionPick,
    pub node: Option<String>,
    pub adaptive: AdaptiveDraft,
    pub direct_nic: Option<String>,
}

impl ActionDraft {
    /// Fresh selector state; `kind` comes from `default_udp_kind` when the
    /// UDP split opens so a proxied TCP action never silently becomes UDP.
    pub fn new(kind: ActionPick, window: &mut Window, cx: &mut App) -> Self {
        Self {
            kind,
            node: None,
            adaptive: AdaptiveDraft {
                candidates: Vec::new(),
                max_latency: Field::new_uint("100", tr::latency_placeholder, 9, window, cx),
                fallback: false,
            },
            direct_nic: None,
        }
    }

    pub(super) fn from_action(action: &RuleAction, window: &mut Window, cx: &mut App) -> Self {
        let mut draft = Self::new(ActionPick::Direct, window, cx);
        match action {
            RuleAction::Direct | RuleAction::DirectNic(_) => {
                draft.kind = ActionPick::Direct;
                draft.direct_nic = match action {
                    RuleAction::DirectNic(id) => Some(id.clone()),
                    _ => None,
                };
            }
            RuleAction::Block => draft.kind = ActionPick::Block,
            RuleAction::Proxy(id) => {
                draft.kind = ActionPick::Proxy;
                draft.node = Some(id.clone());
            }
            RuleAction::AdaptiveGroup {
                candidates,
                fallback_direct,
                max_latency_ms,
            } => {
                draft.kind = ActionPick::Adaptive;
                draft.adaptive.candidates = candidates.clone();
                draft.adaptive.fallback = *fallback_direct;
                draft.adaptive.max_latency = Field::new_uint(
                    max_latency_ms.to_string(),
                    tr::latency_placeholder,
                    9,
                    window,
                    cx,
                );
            }
        }
        draft
    }

    /// The GPUI-free spec snapshot taken at submit time.
    pub(super) fn spec(&self, cx: &App) -> ActionSpec {
        ActionSpec {
            pick: self.kind,
            node: self.node.clone(),
            candidates: self.adaptive.candidates.clone(),
            max_latency: self.adaptive.max_latency.text(cx),
            fallback: self.adaptive.fallback,
            direct_nic: self.direct_nic.clone(),
        }
    }
}

pub struct RuleDraft {
    pub(super) original: Option<RoutingRule>,
    pub(in crate::ui) issue: Option<Issue>,
    pub is_default: bool,
    pub place: PlaceChoice,
    pub name: Field,
    pub group: Field,
    pub tags: Field,
    pub priority: Field,
    pub priority_custom: bool,
    /// Text the "normal" preset just wrote; its echo must not mark the weight custom.
    pub priority_follow: Option<String>,
    pub enabled: bool,
    pub apps: Field,
    pub hosts: Field,
    pub ports: Field,
    pub protocol: TransportProtocol,
    pub action: ActionDraft,
    pub udp: Option<ActionDraft>,
    pub nic_any: bool,
    pub nic_id: Option<String>,
    pub udp_nic: UdpNic,
    /// Nodes picked for UDP whose UDP switch the save turns on.
    pub udp_enable: std::collections::HashSet<String>,
    pub nic_missing_policy: NicMissingPolicy,
    /// Saved rule had both host lists with legacy AND semantics.
    pub legacy_and_pending: bool,
    /// User clicked 【改为任一匹配】 on such a rule.
    pub legacy_and_accepted: bool,
    /// Any action/nic/protocol edit; until then, and while the controls show
    /// what was loaded, a save keeps the stored actions verbatim.
    pub action_touched: bool,
    /// Snapshot captured when the draft opened so closing can skip confirmation
    /// if nothing changed.
    pub(super) initial: Values,
    pub(super) _subs: Vec<Subscription>,
}

/// Re-render the form on every keystroke so the chips previews stay live.
pub(super) fn watch(
    field: &Field,
    subs: &mut Vec<Subscription>,
    cx: &mut Context<crate::ui::ProxyFilterApp>,
) {
    let entity = field.entity();
    subs.push(cx.subscribe(&entity, |_, _, event: &InputEvent, cx| {
        if matches!(event, InputEvent::Change) {
            cx.notify();
        }
    }));
}

impl RuleDraft {
    pub fn original_id(&self) -> Option<&str> {
        self.original.as_ref().map(|rule| rule.id.as_str())
    }

    /// Saved weight of the rule being edited, if any.
    pub fn original_priority(&self) -> Option<i32> {
        self.original.as_ref().map(|rule| rule.priority)
    }

    /// Configure this draft as the built-in Default rule editor with its initial enabled state.
    pub fn configure_default(&mut self, enabled: bool) {
        self.is_default = true;
        self.enabled = enabled;
        self.initial.enabled = enabled;
    }

    /// Whether any editable field differs from when the draft was opened.
    pub fn is_dirty(&self, cx: &App) -> bool {
        if self.is_default {
            self.action.spec(cx) != self.initial.action || self.enabled != self.initial.enabled
        } else {
            self.values(cx) != self.initial
        }
    }

    /// Whether closing the draft would lose something. Looking at a saved
    /// rule loses nothing until a field changes; a new rule a picker or a
    /// template filled in holds its content even before it is touched.
    pub fn holds_work(&self, saved: bool, cx: &App) -> bool {
        worth_keeping(self.is_dirty(cx), saved, self.is_default, || {
            [&self.name, &self.apps, &self.hosts, &self.ports]
                .iter()
                .any(|field| !field.text(cx).trim().is_empty())
        })
    }

    /// Repaint the placeholders that carry copy; values, IME and undo state
    /// are untouched, so switching language never clears an edit.
    pub(in crate::ui) fn refresh_language(&self, window: &mut Window, cx: &mut App) {
        self.name.refresh(window, cx);
        self.group.refresh(window, cx);
        self.tags.refresh(window, cx);
        self.priority.refresh(window, cx);
        self.apps.refresh(window, cx);
        self.hosts.refresh(window, cx);
        self.ports.refresh(window, cx);
        self.action.adaptive.max_latency.refresh(window, cx);
        if let Some(udp) = &self.udp {
            udp.adaptive.max_latency.refresh(window, cx);
        }
    }

    /// Resolved against the current language on every render, so the last
    /// error follows a live locale switch without being recomputed.
    pub fn issue_at(&self, slot: super::validation::Slot) -> Option<String> {
        self.issue
            .as_ref()
            .filter(|issue| issue.slot == slot)
            .map(|issue| issue.text())
    }

    /// Clone drafts insert right after their source rule on save.
    pub fn clone_after(&mut self, id: String) {
        self.place = PlaceChoice::After(id);
    }

    /// Any action/nic/protocol edit makes the next save re-derive the stored
    /// actions from the controls.
    pub fn touch_action(&mut self) {
        self.action_touched = true;
    }

    pub(super) fn values(&self, cx: &App) -> Values {
        Values {
            name: self.name.text(cx),
            group: self.group.text(cx),
            tags: self.tags.text(cx),
            priority: self.priority.text(cx),
            enabled: self.enabled,
            apps: self.apps.text(cx),
            hosts: self.hosts.text(cx),
            ports: self.ports.text(cx),
            protocol: self.protocol,
            action: self.action.spec(cx),
            udp: self.udp.as_ref().map(|form| form.spec(cx)),
            nic_any: self.nic_any,
            nic_id: self.nic_id.clone(),
            udp_nic: self.udp_nic.clone(),
            nic_missing_policy: self.nic_missing_policy,
            legacy_and_accepted: self.legacy_and_accepted,
        }
    }
}

/// An edited draft is kept, and so is a new one that already has content.
/// A saved rule that was only looked at is not.
fn worth_keeping(
    dirty: bool,
    saved: bool,
    is_default: bool,
    has_content: impl FnOnce() -> bool,
) -> bool {
    dirty || (!saved && !is_default && has_content())
}

#[cfg(test)]
mod work_tests {
    use super::worth_keeping;

    #[test]
    fn only_a_change_or_new_content_holds_a_draft() {
        assert!(
            !worth_keeping(false, true, false, || true),
            "looked at only"
        );
        assert!(worth_keeping(true, true, false, || true), "edited");
        assert!(
            worth_keeping(false, false, false, || true),
            "filled by a picker"
        );
        assert!(
            !worth_keeping(false, false, false, || false),
            "empty new rule"
        );
        assert!(
            !worth_keeping(false, false, true, || true),
            "default rule viewed"
        );
    }
}
