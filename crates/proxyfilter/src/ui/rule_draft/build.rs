//! Construction of `RuleDraft` from a stored rule (or the nic-binding
//! entry point) and the submit-time conversion into a candidate config.
use super::action::{self, NicSel};
use super::draft::{watch, ActionDraft, PlaceChoice, RuleDraft};
use super::validation::{self, action_at, blank, Slot};
use crate::i18n::{rule_editor as tr, rules::editor as editor_tr};
use crate::ui::fields::{fresh_id, Field};
use gpui_kit::*;
use proxyfilter_core::{
    insert_rule_with_default, shadowed_by_with_default, sort_preserving_priorities, AppConfig,
    NicMissingPolicy, RoutingRule, RuleAction, TransportProtocol, DEFAULT_RULE_ID,
};

impl RuleDraft {
    /// `action` seeds a brand-new draft; for saved rules the stored action
    /// wins and `action` only matters through the nic-binding entry point.
    pub(super) fn build(
        original: Option<RoutingRule>,
        process: String,
        action: RuleAction,
        window: &mut Window,
        cx: &mut Context<crate::ui::ProxyFilterApp>,
    ) -> Self {
        let values = original.as_ref().map(validation::values_from_rule);
        let (name, group, tags, priority, apps, hosts, ports, protocol, enabled) = match &values {
            Some(v) => (
                v.name.clone(),
                v.group.clone(),
                v.tags.clone(),
                v.priority.clone(),
                v.apps.clone(),
                v.hosts.clone(),
                v.ports.clone(),
                v.protocol,
                v.enabled,
            ),
            None => (
                process.clone(),
                String::new(),
                String::new(),
                "0".to_owned(),
                process,
                String::new(),
                String::new(),
                TransportProtocol::Any,
                true,
            ),
        };
        Self::assemble_with_meta(
            original,
            name,
            group,
            tags,
            priority,
            apps,
            hosts,
            ports,
            protocol,
            enabled,
            action,
            PlaceChoice::Top,
            window,
            cx,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn assemble(
        original: Option<RoutingRule>,
        name: String,
        priority: String,
        apps: String,
        hosts: String,
        ports: String,
        protocol: TransportProtocol,
        enabled: bool,
        action: RuleAction,
        place: PlaceChoice,
        window: &mut Window,
        cx: &mut Context<crate::ui::ProxyFilterApp>,
    ) -> Self {
        let (group, tags) = original
            .as_ref()
            .map(|r| (r.group.clone().unwrap_or_default(), r.tags.join("; ")))
            .unwrap_or_default();
        Self::assemble_with_meta(
            original, name, group, tags, priority, apps, hosts, ports, protocol, enabled, action,
            place, window, cx,
        )
    }

    /// Shared tail of `build`/`build_seeded`: text fields, action/UDP/nic drafts and subscriptions.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn assemble_with_meta(
        original: Option<RoutingRule>,
        name: String,
        group: String,
        tags: String,
        priority: String,
        apps: String,
        hosts: String,
        ports: String,
        protocol: TransportProtocol,
        enabled: bool,
        action: RuleAction,
        place: PlaceChoice,
        window: &mut Window,
        cx: &mut Context<crate::ui::ProxyFilterApp>,
    ) -> Self {
        let (name_f, group_f, tags_f, apps_f, hosts_f, ports_f) = {
            let mut field = |s: String, hint: fn() -> &'static str| Field::new(s, hint, window, cx);
            (
                field(name, tr::name_placeholder),
                field(group, editor_tr::group_placeholder),
                field(tags, editor_tr::tags_placeholder),
                field(apps, tr::processes_placeholder),
                field(hosts, tr::hosts_label),
                field(ports, tr::ports_label),
            )
        };
        let priority_f = Field::new_int(priority, editor_tr::priority_placeholder, 11, window, cx);
        let rule = original.as_ref();
        let (action_draft, udp_draft, nic_any, nic_id, nic_missing_policy, pending, place) =
            match rule {
                Some(saved) => {
                    let nic = action::draft_nic(saved);
                    (
                        ActionDraft::from_action(&saved.action, window, cx),
                        saved
                            .udp_action
                            .as_ref()
                            .map(|udp| ActionDraft::from_action(udp, window, cx)),
                        matches!(nic, NicSel::Any),
                        match nic {
                            NicSel::Id(id) => Some(id),
                            NicSel::Any => None,
                        },
                        saved.nic_missing_policy,
                        !saved.domains.is_empty()
                            && !saved.cidrs.is_empty()
                            && !saved.match_any_host,
                        PlaceChoice::Top,
                    )
                }
                None => {
                    // The `action` parameter carries `DirectNic` ids from the
                    // per-adapter 「新建直连规则」 entry point.
                    let nic = match &action {
                        RuleAction::DirectNic(id) => NicSel::Id(id.clone()),
                        _ => NicSel::Any,
                    };
                    (
                        ActionDraft::from_action(&action, window, cx),
                        None,
                        matches!(nic, NicSel::Any),
                        match nic {
                            NicSel::Id(id) => Some(id),
                            NicSel::Any => None,
                        },
                        NicMissingPolicy::FallbackDirect,
                        false,
                        place,
                    )
                }
            };
        let udp_nic = rule.map(action::draft_udp_nic).unwrap_or_default();
        let initial = validation::Values {
            name: name_f.text(cx),
            group: group_f.text(cx),
            tags: tags_f.text(cx),
            priority: priority_f.text(cx),
            enabled,
            apps: apps_f.text(cx),
            hosts: hosts_f.text(cx),
            ports: ports_f.text(cx),
            protocol,
            action: action_draft.spec(cx),
            udp: udp_draft.as_ref().map(|form| form.spec(cx)),
            nic_any,
            nic_id: nic_id.clone(),
            udp_nic: udp_nic.clone(),
            nic_missing_policy,
            legacy_and_accepted: false,
        };
        let mut draft = Self {
            original,
            issue: None,
            is_default: false,
            place,
            name: name_f,
            group: group_f,
            tags: tags_f,
            priority: priority_f,
            priority_custom: false,
            priority_follow: None,
            enabled,
            apps: apps_f,
            hosts: hosts_f,
            ports: ports_f,
            protocol,
            action: action_draft,
            udp: udp_draft,
            nic_any,
            nic_id,
            udp_nic,
            udp_enable: Default::default(),
            nic_missing_policy,
            legacy_and_pending: pending,
            legacy_and_accepted: false,
            action_touched: false,
            initial,
            _subs: Vec::new(),
        };
        let mut subs = Vec::new();
        watch(&draft.name, &mut subs, cx);
        watch(&draft.group, &mut subs, cx);
        watch(&draft.tags, &mut subs, cx);
        let p_entity = draft.priority.entity();
        subs.push(cx.subscribe(
            &p_entity,
            |app, _, event: &gpui_kit::component::input::InputEvent, cx| {
                if matches!(event, gpui_kit::component::input::InputEvent::Change) {
                    if let Some(d) = &mut app.rule {
                        let text = d.priority.text(cx);
                        if d.priority_follow.as_deref() != Some(text.as_str()) {
                            d.priority_custom = true;
                            d.priority_follow = None;
                        }
                    }
                    cx.notify();
                }
            },
        ));
        watch(&draft.apps, &mut subs, cx);
        watch(&draft.hosts, &mut subs, cx);
        watch(&draft.ports, &mut subs, cx);
        watch(&draft.action.adaptive.max_latency, &mut subs, cx);
        if let Some(udp) = &draft.udp {
            watch(&udp.adaptive.max_latency, &mut subs, cx);
        }
        draft._subs = subs;
        draft
    }

    /// Returns the saved rule id (`None` for the default action). Never
    /// writes to disk or publishes; `save_rule` owns the apply step.
    pub(super) fn prepare(
        &self,
        cfg: &mut AppConfig,
        selected: Option<&str>,
        cx: &App,
    ) -> Result<Option<String>, validation::Issue> {
        if self.is_default {
            let spec = self.action.spec(cx);
            let action = spec.to_action(&NicSel::Any, Slot::Action)?;
            action_at(
                &action,
                &cfg.proxies,
                &cfg.proxy_groups,
                &cfg.proxy_chains,
                Slot::Action,
            )?;
            cfg.default_action = action;
            cfg.default_rule_enabled = self.enabled;
            return Ok(None);
        }
        let values = self.values(cx);
        let preserve =
            self.original.is_some() && !self.action_touched && values.same_routing(&self.initial);
        let rule = values.apply(
            self.original
                .clone()
                .unwrap_or_else(|| blank(fresh_id("rule"))),
            preserve,
        )?;
        action_at(
            &rule.action,
            &cfg.proxies,
            &cfg.proxy_groups,
            &cfg.proxy_chains,
            Slot::Action,
        )?;
        if let Some(udp) = &rule.udp_action {
            action_at(
                udp,
                &cfg.proxies,
                &cfg.proxy_groups,
                &cfg.proxy_chains,
                Slot::UdpAction,
            )?;
        }
        enable_picked_udp(cfg, &rule, &self.udp_enable);
        let id = rule.id.clone();
        // Existing rules preserve custom priority ordering without overwriting
        // other rules' weights. New rules with an explicit priority preserve
        // all weights and resolve ties using the chosen placement.
        if let Some(target) = cfg.rules.iter_mut().find(|r| r.id == rule.id) {
            *target = rule;
            sort_preserving_priorities(&mut cfg.rules);
        } else if self.priority_custom {
            let insert_at = match self.place.resolve(selected) {
                proxyfilter_core::Place::Top => 0,
                proxyfilter_core::Place::Bottom => cfg.rules.len(),
                proxyfilter_core::Place::After(anchor) => cfg
                    .rules
                    .iter()
                    .position(|r| r.id == anchor)
                    .map(|p| p + 1)
                    .unwrap_or(cfg.rules.len()),
            };
            cfg.rules.insert(insert_at.min(cfg.rules.len()), rule);
            sort_preserving_priorities(&mut cfg.rules);
        } else {
            insert_rule_with_default(
                &mut cfg.rules,
                &mut cfg.default_rule_priority,
                rule,
                self.place.resolve(selected),
            )
            .map_err(|_| Slot::Save.issue(tr::reason_insert))?;
        }
        Ok(Some(id))
    }

    /// Evaluate whether the live draft is shadowed by an enabled higher-priority rule
    /// (including an enabled built-in Default rule placed above it).
    pub(in crate::ui) fn preview_shadowed_by(
        &self,
        rules: &[RoutingRule],
        default_enabled: bool,
        default_priority: Option<i32>,
        selected: Option<&str>,
        cx: &App,
    ) -> Option<usize> {
        if self.is_default || !self.enabled {
            return None;
        }
        let mut preview_rules = rules.to_vec();
        let mut preview_default_priority = default_priority;
        let base = self
            .original
            .clone()
            .unwrap_or_else(|| blank("__draft_preview__".into()));
        let rule = match self.values(cx).apply(base, true) {
            Ok(r) => r,
            Err(_) => {
                return self.original_id().and_then(|id| {
                    shadowed_by_with_default(rules, default_enabled, default_priority)
                        .get(id)
                        .copied()
                });
            }
        };
        let id = rule.id.clone();
        if let Some(target) = preview_rules.iter_mut().find(|r| r.id == id) {
            *target = rule;
            sort_preserving_priorities(&mut preview_rules);
        } else if !self.priority_custom {
            let place = self.place.resolve(selected);
            let _ = insert_rule_with_default(
                &mut preview_rules,
                &mut preview_default_priority,
                rule,
                place,
            );
        } else {
            let insert_at = match self.place.resolve(selected) {
                proxyfilter_core::Place::Top => 0,
                proxyfilter_core::Place::Bottom => preview_rules.len(),
                proxyfilter_core::Place::After(anchor) if anchor == DEFAULT_RULE_ID => {
                    preview_rules.len()
                }
                proxyfilter_core::Place::After(anchor) => preview_rules
                    .iter()
                    .position(|r| r.id == anchor)
                    .map(|p| p + 1)
                    .unwrap_or(preview_rules.len()),
            };
            preview_rules.insert(insert_at.min(preview_rules.len()), rule);
            sort_preserving_priorities(&mut preview_rules);
        }
        shadowed_by_with_default(&preview_rules, default_enabled, preview_default_priority)
            .get(&id)
            .copied()
    }
}

/// Turn on UDP for the nodes this draft picked for UDP while it was off. Only
/// nodes the saved rule still sends UDP to are changed.
pub(super) fn enable_picked_udp(
    cfg: &mut AppConfig,
    rule: &RoutingRule,
    picked: &std::collections::HashSet<String>,
) {
    let udp = match rule.protocol {
        TransportProtocol::Udp => Some(&rule.action),
        TransportProtocol::Any => rule.udp_action.as_ref(),
        _ => None,
    };
    for node in &mut cfg.proxies {
        let used = match udp {
            Some(RuleAction::Proxy(id)) => *id == node.id,
            Some(RuleAction::AdaptiveGroup { candidates, .. }) => candidates.contains(&node.id),
            _ => false,
        };
        if used && picked.contains(&node.id) && action::udp_fit(node) == action::UdpFit::Disabled {
            node.supports_udp = true;
        }
    }
}
