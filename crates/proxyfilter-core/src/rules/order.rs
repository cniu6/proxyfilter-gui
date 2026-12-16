//! Pure helpers that reorder routing rules without touching the evaluator.
//!
//! Evaluation order is priority descending with input order breaking ties.
//! Every mutating helper rewrites the `Vec` into evaluation order and then
//! normalizes priorities, so storage order, display order and priority order
//! always agree for every consumer.

use super::RoutingRule;
use anyhow::{ensure, Result};
use std::cmp::Reverse;

/// Stable synthetic ID used for the built-in Default rule across reordering and UI selection.
pub const DEFAULT_RULE_ID: &str = "__default__";

/// One entry in the unified evaluation order combining user rules and the built-in Default rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OrderEntry {
    Rule(usize),
    Default,
}

/// Indices of `rules` in evaluation order: priority descending, input order breaks ties.
pub fn evaluation_order(rules: &[RoutingRule]) -> Vec<usize> {
    let mut order: Vec<usize> = (0..rules.len()).collect();
    order.sort_unstable_by_key(|&i| (Reverse(rules[i].priority), i));
    order
}

/// Unified evaluation order combining user rules and the built-in Default rule.
/// When `default_priority` is `None`, the Default rule sits at the bottom after all user rules.
/// When `Some(dp)`, it is ordered by priority descending (user rules win ties at equal priority).
pub fn evaluation_order_with_default(
    rules: &[RoutingRule],
    default_priority: Option<i32>,
) -> Vec<OrderEntry> {
    let user_order = evaluation_order(rules);
    let Some(dp) = default_priority else {
        let mut out: Vec<OrderEntry> = user_order.into_iter().map(OrderEntry::Rule).collect();
        out.push(OrderEntry::Default);
        return out;
    };
    let mut out = Vec::with_capacity(rules.len() + 1);
    let mut inserted = false;
    for idx in user_order {
        if !inserted && rules[idx].priority < dp {
            out.push(OrderEntry::Default);
            inserted = true;
        }
        out.push(OrderEntry::Rule(idx));
    }
    if !inserted {
        out.push(OrderEntry::Default);
    }
    out
}

/// Single-step or edge placement within the evaluation order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Move {
    Up,
    Down,
    Top,
    Bottom,
}

/// Insertion point expressed in evaluation order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place<'a> {
    Top,
    Bottom,
    After(&'a str),
}

/// Rebuild `rules` in the given index order.
fn apply_order(rules: &mut Vec<RoutingRule>, order: Vec<usize>) -> Vec<RoutingRule> {
    let mut slots: Vec<Option<RoutingRule>> = std::mem::take(rules).into_iter().map(Some).collect();
    order
        .into_iter()
        .map(|i| slots[i].take().expect("evaluation order covers every rule"))
        .collect()
}

/// `(len - position) * 10`, clamped so absurd profile sizes cannot wrap `i32`.
fn normalized_priority(len: usize, position: usize) -> i32 {
    let steps = len.saturating_sub(position).min(i32::MAX as usize / 10);
    steps as i32 * 10
}

/// Rewrite priorities on a vec already held in evaluation order. Sorting by
/// the stale priorities here would silently undo the requested placement.
fn rewrite_priorities(rules: &mut [RoutingRule]) {
    let len = rules.len();
    for (position, rule) in rules.iter_mut().enumerate() {
        rule.priority = normalized_priority(len, position);
    }
}

/// Move one rule within the evaluation order, then rewrite priorities so the
/// result matches [`normalize_priorities`]. `Ok(false)` means no change.
pub fn move_rule(rules: &mut Vec<RoutingRule>, id: &str, how: Move) -> Result<bool> {
    let order = evaluation_order(rules);
    let Some(source) = order.iter().position(|&i| rules[i].id == id) else {
        return Err(anyhow::anyhow!("找不到指定的规则"));
    };
    let last = rules.len().saturating_sub(1);
    let target = match how {
        Move::Up => source.checked_sub(1),
        Move::Down => (source < last).then_some(source + 1),
        Move::Top => (source != 0).then_some(0),
        Move::Bottom => (source != last).then_some(last),
    };
    let Some(target) = target else {
        return Ok(false);
    };
    let mut ordered = apply_order(rules, order);
    let rule = ordered.remove(source);
    ordered.insert(target, rule);
    *rules = ordered;
    rewrite_priorities(rules);
    Ok(true)
}

/// Drag-and-drop reorder: place rule `id` at the 0-based evaluation index `target_pos`
/// (clamped to the valid range) and rewrite normalized priorities.
pub fn move_rule_to_index(
    rules: &mut Vec<RoutingRule>,
    id: &str,
    target_pos: usize,
) -> Result<bool> {
    let order = evaluation_order(rules);
    let Some(source) = order.iter().position(|&i| rules[i].id == id) else {
        return Err(anyhow::anyhow!("找不到指定的规则"));
    };
    let last = rules.len().saturating_sub(1);
    let target = target_pos.min(last);
    if source == target {
        return Ok(false);
    }
    let mut ordered = apply_order(rules, order);
    let rule = ordered.remove(source);
    ordered.insert(target, rule);
    *rules = ordered;
    rewrite_priorities(rules);
    Ok(true)
}

/// Drag-and-drop reorder: place rule `id` at the evaluation position of `target_id`
/// and rewrite normalized priorities so top-to-bottom order always matches priority.
pub fn move_rule_to(rules: &mut Vec<RoutingRule>, id: &str, target_id: &str) -> Result<bool> {
    if id == target_id {
        return Ok(false);
    }
    let order = evaluation_order(rules);
    let Some(target) = order.iter().position(|&i| rules[i].id == target_id) else {
        return Err(anyhow::anyhow!("找不到指定的规则"));
    };
    move_rule_to_index(rules, id, target)
}

fn commit_unified_order(
    rules: &mut Vec<RoutingRule>,
    default_priority: &mut Option<i32>,
    ordered_entries: Vec<OrderEntry>,
) {
    let total = ordered_entries.len();
    let mut slots: Vec<Option<RoutingRule>> = std::mem::take(rules).into_iter().map(Some).collect();
    let mut next_rules = Vec::with_capacity(slots.len());
    let mut next_default = None;
    for (pos, entry) in ordered_entries.into_iter().enumerate() {
        let prio = normalized_priority(total, pos);
        match entry {
            OrderEntry::Rule(idx) => {
                let mut r = slots[idx]
                    .take()
                    .expect("evaluation order covers every user rule");
                r.priority = prio;
                next_rules.push(r);
            }
            OrderEntry::Default => {
                next_default = if pos + 1 == total { None } else { Some(prio) };
            }
        }
    }
    *rules = next_rules;
    *default_priority = next_default;
}

/// Move any rule — including the built-in Default rule (`DEFAULT_RULE_ID`) —
/// up, down, to top, or to bottom inside the unified evaluation order.
pub fn move_entry(
    rules: &mut Vec<RoutingRule>,
    default_priority: &mut Option<i32>,
    id: &str,
    how: Move,
) -> Result<bool> {
    let mut order = evaluation_order_with_default(rules, *default_priority);
    let source = if id == DEFAULT_RULE_ID {
        order.iter().position(|e| *e == OrderEntry::Default)
    } else {
        order
            .iter()
            .position(|e| matches!(*e, OrderEntry::Rule(i) if rules[i].id == id))
    };
    let Some(source) = source else {
        return Err(anyhow::anyhow!("找不到指定的规则"));
    };
    let last = order.len().saturating_sub(1);
    let target = match how {
        Move::Up => source.checked_sub(1),
        Move::Down => (source < last).then_some(source + 1),
        Move::Top => (source != 0).then_some(0),
        Move::Bottom => (source != last).then_some(last),
    };
    let Some(target) = target else {
        return Ok(false);
    };
    let entry = order.remove(source);
    order.insert(target, entry);
    commit_unified_order(rules, default_priority, order);
    Ok(true)
}

/// Drag-and-drop reorder across both user rules and the built-in Default rule.
pub fn move_entry_to(
    rules: &mut Vec<RoutingRule>,
    default_priority: &mut Option<i32>,
    id: &str,
    target_id: &str,
) -> Result<bool> {
    if id == target_id {
        return Ok(false);
    }
    let mut order = evaluation_order_with_default(rules, *default_priority);
    let find = |needle: &str| {
        if needle == DEFAULT_RULE_ID {
            order.iter().position(|e| *e == OrderEntry::Default)
        } else {
            order
                .iter()
                .position(|e| matches!(*e, OrderEntry::Rule(i) if rules[i].id == needle))
        }
    };
    let (Some(source), Some(target)) = (find(id), find(target_id)) else {
        return Err(anyhow::anyhow!("找不到指定的规则"));
    };
    if source == target {
        return Ok(false);
    }
    let entry = order.remove(source);
    order.insert(target, entry);
    commit_unified_order(rules, default_priority, order);
    Ok(true)
}

/// Insert a new rule (id must be unique) at the placement, then rewrite
/// priorities so the result matches [`normalize_priorities`].
pub fn insert_rule(rules: &mut Vec<RoutingRule>, rule: RoutingRule, at: Place<'_>) -> Result<()> {
    ensure!(
        rules.iter().all(|existing| existing.id != rule.id),
        "规则 ID 已存在"
    );
    let order = evaluation_order(rules);
    let insert_at = match at {
        Place::Top => 0,
        Place::Bottom => order.len(),
        Place::After(id) => {
            let Some(position) = order.iter().position(|&i| rules[i].id == id) else {
                return Err(anyhow::anyhow!("找不到指定的规则"));
            };
            position + 1
        }
    };
    let mut ordered = apply_order(rules, order);
    ordered.insert(insert_at, rule);
    *rules = ordered;
    rewrite_priorities(rules);
    Ok(())
}

/// Insert a new rule into the unified evaluation order (user rules + built-in Default).
/// - `Place::Top` places the new rule at `#1` even when Default was moved to the top.
/// - `Place::Bottom` keeps Default as the bottom fallback when `default_priority` is `None`,
///   or appends at the true bottom when the user explicitly moved Default higher.
/// - `Place::After(DEFAULT_RULE_ID)` places the new rule immediately after Default.
pub fn insert_rule_with_default(
    rules: &mut Vec<RoutingRule>,
    default_priority: &mut Option<i32>,
    rule: RoutingRule,
    at: Place<'_>,
) -> Result<()> {
    ensure!(
        rule.id != DEFAULT_RULE_ID && rules.iter().all(|existing| existing.id != rule.id),
        "规则 ID 已存在"
    );
    let mut order = evaluation_order_with_default(rules, *default_priority);
    let insert_at = match at {
        Place::Top => 0,
        Place::Bottom => {
            if default_priority.is_none() {
                order.len().saturating_sub(1)
            } else {
                order.len()
            }
        }
        Place::After(anchor) => {
            let position = if anchor == DEFAULT_RULE_ID {
                order.iter().position(|e| *e == OrderEntry::Default)
            } else {
                order
                    .iter()
                    .position(|e| matches!(*e, OrderEntry::Rule(i) if rules[i].id == anchor))
            };
            let Some(position) = position else {
                return Err(anyhow::anyhow!("找不到指定的规则"));
            };
            position + 1
        }
    };
    let new_idx = rules.len();
    rules.push(rule);
    order.insert(insert_at, OrderEntry::Rule(new_idx));
    commit_unified_order(rules, default_priority, order);
    Ok(())
}

/// Reorder the Vec into evaluation order and rewrite priorities as
/// `(len - position) * 10`, so display order == storage order == priority
/// order for every consumer.
pub fn normalize_priorities(rules: &mut Vec<RoutingRule>) {
    let order = evaluation_order(rules);
    *rules = apply_order(rules, order);
    rewrite_priorities(rules);
}

/// Reorder the Vec into `evaluation_order` without altering any custom numeric `priority` values.
pub fn sort_preserving_priorities(rules: &mut Vec<RoutingRule>) {
    let order = evaluation_order(rules);
    *rules = apply_order(rules, order);
}

/// Update one rule's explicit priority while keeping all other rules' numeric priorities intact.
pub fn set_rule_priority(rules: &mut Vec<RoutingRule>, id: &str, priority: i32) -> Result<()> {
    let Some(rule) = rules.iter_mut().find(|r| r.id == id) else {
        return Err(anyhow::anyhow!("找不到指定的规则"));
    };
    rule.priority = priority;
    sort_preserving_priorities(rules);
    Ok(())
}

/// Return a map of `lower_rule_id -> 1-based evaluation position of first shadowing higher rule`,
/// accounting for an enabled built-in Default rule placed above lower user rules.
pub fn shadowed_by_with_default(
    rules: &[RoutingRule],
    default_enabled: bool,
    default_priority: Option<i32>,
) -> std::collections::HashMap<String, usize> {
    use crate::model::TransportProtocol;
    let mut out = std::collections::HashMap::new();
    let order = evaluation_order_with_default(rules, default_priority);
    let mut higher_rules: Vec<(usize, &RoutingRule)> = Vec::new();
    let mut default_pos: Option<usize> = None;
    for (idx, entry) in order.into_iter().enumerate() {
        let pos = idx + 1;
        match entry {
            OrderEntry::Default => {
                if default_enabled {
                    default_pos = Some(pos);
                }
            }
            OrderEntry::Rule(rule_idx) => {
                let lower = &rules[rule_idx];
                if lower.enabled {
                    if let Some(dpos) = default_pos {
                        out.insert(lower.id.clone(), dpos);
                    } else {
                        for &(higher_pos, higher) in &higher_rules {
                            if strictly_covers(higher, lower, TransportProtocol::Any) {
                                out.insert(lower.id.clone(), higher_pos);
                                break;
                            }
                        }
                    }
                    higher_rules.push((pos, lower));
                }
            }
        }
    }
    out
}

/// Return a map of `lower_rule_id -> 1-based evaluation position of first shadowing higher rule`.
/// Only flags guaranteed shadows: both rules enabled, higher rule matches same/broader protocol
/// and every selector dimension on the higher rule is wildcard or covers the lower rule's entries.
pub fn shadowed_by(rules: &[RoutingRule]) -> std::collections::HashMap<String, usize> {
    shadowed_by_with_default(rules, false, None)
}

fn norm_list_covered(higher: &[String], lower: &[String]) -> bool {
    if higher.is_empty() {
        return true;
    }
    if lower.is_empty() {
        return false;
    }
    let set: std::collections::HashSet<String> = higher
        .iter()
        .map(|s| s.trim().to_ascii_lowercase())
        .collect();
    lower
        .iter()
        .all(|item| set.contains(&item.trim().to_ascii_lowercase()))
}

fn strictly_covers(
    higher: &RoutingRule,
    lower: &RoutingRule,
    any_proto: crate::model::TransportProtocol,
) -> bool {
    if higher.protocol != any_proto && higher.protocol != lower.protocol {
        return false;
    }
    if !norm_list_covered(&higher.processes, &lower.processes)
        || !norm_list_covered(&higher.ports, &lower.ports)
    {
        return false;
    }
    if higher.domains.is_empty() && higher.cidrs.is_empty() {
        return true;
    }
    if higher.match_any_host != lower.match_any_host {
        return false;
    }
    norm_list_covered(&higher.domains, &lower.domains)
        && norm_list_covered(&higher.cidrs, &lower.cidrs)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::RuleAction;

    fn rule(id: &str, priority: i32) -> RoutingRule {
        RoutingRule {
            id: id.to_owned(),
            name: id.to_owned(),
            enabled: true,
            priority,
            protocol: crate::model::TransportProtocol::Any,
            processes: vec![],
            domains: vec![],
            cidrs: vec![],
            ports: vec![],
            action: RuleAction::Direct,
            preferred_engine: None,
            anti_cheat_safe: false,
            via_nic: None,
            nic_missing_policy: Default::default(),
            udp_action: None,
            match_any_host: false,
            notes: String::new(),
            tags: Vec::new(),
            hit_count: 0,
        }
    }

    fn ids(rules: &[RoutingRule]) -> Vec<String> {
        rules.iter().map(|r| r.id.clone()).collect()
    }

    #[test]
    fn evaluation_order_sorts_priority_then_input() {
        let rules = vec![rule("a", 1), rule("b", 9), rule("c", 9), rule("d", -3)];
        assert_eq!(evaluation_order(&rules), vec![1, 2, 0, 3]);
    }

    #[test]
    fn move_rule_steps_within_evaluation_order() {
        // Storage order is irrelevant; evaluation order is top, mid, low.
        let mut rules = vec![rule("low", 1), rule("top", 9), rule("mid", 5)];
        assert!(move_rule(&mut rules, "mid", Move::Up).unwrap());
        assert_eq!(ids(&rules), vec!["mid", "top", "low"]);
        assert_eq!(rules[0].priority, 30);
        // Already first: no change, priorities untouched.
        assert!(!move_rule(&mut rules, "mid", Move::Up).unwrap());
        assert_eq!(rules[0].priority, 30);
        assert!(move_rule(&mut rules, "mid", Move::Bottom).unwrap());
        assert_eq!(ids(&rules), vec!["top", "low", "mid"]);
        assert!(move_rule(&mut rules, "low", Move::Up).unwrap());
        assert_eq!(ids(&rules), vec!["low", "top", "mid"]);
        assert!(move_rule(&mut rules, "top", Move::Down).unwrap());
        assert_eq!(ids(&rules), vec!["low", "mid", "top"]);
        assert!(!move_rule(&mut rules, "top", Move::Down).unwrap());
        assert!(move_rule(&mut rules, "missing", Move::Up).is_err());
    }

    #[test]
    fn move_rule_to_places_rule_and_rewrites_priorities() {
        let mut rules = vec![rule("a", 30), rule("b", 20), rule("c", 10)];
        assert!(move_rule_to(&mut rules, "c", "a").unwrap());
        assert_eq!(ids(&rules), vec!["c", "a", "b"]);
        assert_eq!(rules[0].priority, 30);
        assert_eq!(rules[1].priority, 20);
        assert_eq!(rules[2].priority, 10);
        assert!(move_rule_to(&mut rules, "c", "b").unwrap());
        assert_eq!(ids(&rules), vec!["a", "b", "c"]);
        assert!(!move_rule_to(&mut rules, "a", "a").unwrap());
        assert!(move_rule_to(&mut rules, "missing", "a").is_err());
        assert!(move_rule_to(&mut rules, "a", "missing").is_err());
        assert!(move_rule_to_index(&mut rules, "c", 0).unwrap());
        assert_eq!(ids(&rules), vec!["c", "a", "b"]);
        assert!(move_rule_to_index(&mut rules, "c", 99).unwrap());
        assert_eq!(ids(&rules), vec!["a", "b", "c"]);
        assert!(!move_rule_to_index(&mut rules, "c", 2).unwrap());
    }

    #[test]
    fn insert_rule_places_and_normalizes() {
        // Evaluation order of [a(1), b(2)] is b, a.
        let mut rules = vec![rule("a", 1), rule("b", 2)];
        insert_rule(&mut rules, rule("x", 99), Place::Top).unwrap();
        assert_eq!(ids(&rules), vec!["x", "b", "a"]);
        insert_rule(&mut rules, rule("y", 0), Place::Bottom).unwrap();
        assert_eq!(ids(&rules), vec!["x", "b", "a", "y"]);
        insert_rule(&mut rules, rule("z", 0), Place::After("a")).unwrap();
        assert_eq!(ids(&rules), vec!["x", "b", "a", "z", "y"]);
        assert!(insert_rule(&mut rules, rule("a", 0), Place::Top).is_err());
        assert!(insert_rule(&mut rules, rule("w", 0), Place::After("missing")).is_err());
        // Failed inserts leave the list untouched.
        assert_eq!(ids(&rules), vec!["x", "b", "a", "z", "y"]);
    }

    #[test]
    fn normalize_is_idempotent_and_covers_edge_priorities() {
        let mut rules = vec![
            rule("neg", -5),
            rule("max", i32::MAX),
            rule("min", i32::MIN),
            rule("tie-a", 7),
            rule("tie-b", 7),
        ];
        normalize_priorities(&mut rules);
        let first = ids(&rules);
        assert_eq!(first, vec!["max", "tie-a", "tie-b", "neg", "min"]);
        assert_eq!(
            rules.iter().map(|r| r.priority).collect::<Vec<_>>(),
            vec![50, 40, 30, 20, 10]
        );
        normalize_priorities(&mut rules);
        assert_eq!(ids(&rules), first);
        assert_eq!(evaluation_order(&rules), vec![0, 1, 2, 3, 4]);
    }

    #[test]
    fn normalized_order_preserves_engine_decisions() {
        use crate::model::TransportProtocol;
        use crate::rules::{FlowQuery, RuleEngine};
        let mut rules = vec![
            rule("min", i32::MIN),
            rule("tie-a", 7),
            rule("neg", -5),
            rule("max", i32::MAX),
            rule("tie-b", 7),
        ];
        for (index, domain, action) in [
            (0usize, "min.example", RuleAction::Block),
            (1, "tie.example", RuleAction::DirectNic("n".into())),
            (2, "neg.example", RuleAction::Direct),
            (3, "max.example", RuleAction::Block),
            (4, "tie.example", RuleAction::Direct),
        ] {
            rules[index].domains = vec![domain.into()];
            rules[index].action = action;
        }
        let engine = RuleEngine::new(rules.clone(), vec![], RuleAction::Block);
        let decide = |engine: &RuleEngine, domain: &str| {
            let outcome = engine.evaluate(&FlowQuery {
                process_name: "",
                process_path: "",
                dst_domain: Some(domain),
                dst_ip: None,
                dst_port: 443,
                protocol: TransportProtocol::Tcp,
            });
            (outcome.rule_id, outcome.action)
        };
        let before: Vec<_> = ["min", "tie", "neg", "max", "other"]
            .iter()
            .map(|d| decide(&engine, &format!("{d}.example")))
            .collect();
        // tie-a and tie-b share priority and domain; input order keeps tie-a first.
        assert_eq!(before[1].0, "tie-a");
        normalize_priorities(&mut rules);
        let engine = RuleEngine::new(rules, vec![], RuleAction::Block);
        let after: Vec<_> = ["min", "tie", "neg", "max", "other"]
            .iter()
            .map(|d| decide(&engine, &format!("{d}.example")))
            .collect();
        assert_eq!(before, after);
    }

    #[test]
    fn default_rule_can_move_up_down_and_shadows_lower_rules_when_enabled() {
        let mut rules = vec![rule("a", 20), rule("b", 10)];
        rules[0].domains = vec!["a.example".into()];
        rules[1].domains = vec!["b.example".into()];
        let mut dp = None;

        // Default starts at bottom (#3). Moving Up puts it between a (#1) and b (#3).
        assert!(move_entry(&mut rules, &mut dp, DEFAULT_RULE_ID, Move::Up).unwrap());
        assert_eq!(
            evaluation_order_with_default(&rules, dp),
            vec![
                OrderEntry::Rule(0),
                OrderEntry::Default,
                OrderEntry::Rule(1)
            ]
        );
        assert!(dp.is_some());
        // Rule b sits below enabled Default (#2) -> shadowed by #2.
        assert_eq!(
            shadowed_by_with_default(&rules, true, dp).get("b"),
            Some(&2)
        );
        // When Default is disabled, rule b is no longer shadowed by it.
        assert!(shadowed_by_with_default(&rules, false, dp).is_empty());

        // Move Default to Top (#1).
        assert!(move_entry(&mut rules, &mut dp, DEFAULT_RULE_ID, Move::Top).unwrap());
        assert_eq!(
            evaluation_order_with_default(&rules, dp),
            vec![
                OrderEntry::Default,
                OrderEntry::Rule(0),
                OrderEntry::Rule(1)
            ]
        );
        // Drag rule a above Default (to Default's position -> index 0).
        assert!(move_entry_to(&mut rules, &mut dp, "a", DEFAULT_RULE_ID).unwrap());
        assert_eq!(
            evaluation_order_with_default(&rules, dp),
            vec![
                OrderEntry::Rule(0),
                OrderEntry::Default,
                OrderEntry::Rule(1)
            ]
        );
        // Move Default back to Bottom clears default_priority to None.
        assert!(move_entry(&mut rules, &mut dp, DEFAULT_RULE_ID, Move::Bottom).unwrap());
        assert_eq!(dp, None);
    }

    #[test]
    fn insert_rule_with_default_handles_top_bottom_and_after_default() {
        let mut rules = vec![rule("a", 20)];
        let mut dp = None;
        // Normal bottom insert keeps Default as fallback (dp == None).
        insert_rule_with_default(&mut rules, &mut dp, rule("b", 0), Place::Bottom).unwrap();
        assert_eq!(ids(&rules), vec!["a", "b"]);
        assert_eq!(dp, None);

        // Move Default to Top (#1), then insert at Top -> lands ABOVE Default.
        assert!(move_entry(&mut rules, &mut dp, DEFAULT_RULE_ID, Move::Top).unwrap());
        insert_rule_with_default(&mut rules, &mut dp, rule("top", 0), Place::Top).unwrap();
        assert_eq!(
            evaluation_order_with_default(&rules, dp),
            vec![
                OrderEntry::Rule(0),
                OrderEntry::Default,
                OrderEntry::Rule(1),
                OrderEntry::Rule(2),
            ]
        );
        assert_eq!(rules[0].id, "top");

        // Insert right after Default -> lands between Default and a.
        insert_rule_with_default(
            &mut rules,
            &mut dp,
            rule("after_def", 0),
            Place::After(DEFAULT_RULE_ID),
        )
        .unwrap();
        assert_eq!(
            evaluation_order_with_default(&rules, dp),
            vec![
                OrderEntry::Rule(0),
                OrderEntry::Default,
                OrderEntry::Rule(1),
                OrderEntry::Rule(2),
                OrderEntry::Rule(3),
            ]
        );
        assert_eq!(rules[1].id, "after_def");
    }
}
