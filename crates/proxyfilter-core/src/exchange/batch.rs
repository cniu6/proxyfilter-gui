//! Lossless copy/paste batch exchange for routing rules and upstream proxies.
//!
//! Exports canonical TOML (preserving groups, tags, chains, UDP overrides and
//! credentials). Imports accept strict TOML or JSON (including bare JSON arrays)
//! and never expose node endpoints or secrets in preview summaries.

use crate::chain::ProxyChain;
use crate::config::{AppConfig, MAX_PROFILE_BYTES};
use crate::issue::Issue;
use crate::model::{ProxyGroup, ProxyNode, RoutingRule};
use crate::rules::{evaluation_order_with_default, OrderEntry, DEFAULT_RULE_ID};
use anyhow::{anyhow, ensure, Result};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

/// How a pasted batch merges into the live configuration.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BatchImportMode {
    /// Append items, remapping any colliding IDs cleanly.
    #[default]
    Append,
    /// Replace all existing items of this kind (validated atomically).
    Replace,
}

/// Serialized envelope for copying or pasting routing rules.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RulesBatch {
    #[serde(default)]
    pub rules: Vec<RoutingRule>,
}

/// Serialized envelope for copying or pasting nodes, proxy groups and chains.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProxiesBatch {
    #[serde(default)]
    pub proxies: Vec<ProxyNode>,
    #[serde(default)]
    pub proxy_groups: Vec<ProxyGroup>,
    #[serde(default)]
    pub proxy_chains: Vec<ProxyChain>,
}

/// Redacted preview counts for a parsed rules batch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RulesBatchSummary {
    pub rules: usize,
    pub groups: usize,
    pub tags: usize,
}

/// Redacted preview counts for a parsed proxies batch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProxiesBatchSummary {
    pub nodes: usize,
    pub groups: usize,
    pub chains: usize,
}

fn check_size(raw: &str) -> Result<&str> {
    ensure!(raw.len() <= MAX_PROFILE_BYTES, Issue::ProfileSize);
    Ok(raw.strip_prefix('\u{feff}').unwrap_or(raw))
}

fn fresh_unique(
    taken: &mut HashSet<String>,
    prefix: &str,
    gen_id: &impl Fn(&str) -> String,
) -> String {
    for _ in 0..64 {
        let candidate = gen_id(prefix);
        if !candidate.is_empty() && candidate != DEFAULT_RULE_ID && taken.insert(candidate.clone())
        {
            return candidate;
        }
    }
    let mut seq = taken.len() + 1;
    loop {
        let candidate = format!("{prefix}-{seq}");
        if taken.insert(candidate.clone()) {
            return candidate;
        }
        seq += 1;
    }
}

/// Serialize routing rules as canonical pretty TOML suitable for clipboard copy.
pub fn export_rules_batch(rules: &[RoutingRule]) -> Result<String> {
    let payload = RulesBatch {
        rules: rules.to_vec(),
    };
    let text = toml::to_string_pretty(&payload).map_err(|_| anyhow!(Issue::TomlExport))?;
    ensure!(text.len() <= MAX_PROFILE_BYTES, Issue::ProfileSize);
    Ok(text)
}

/// Serialize proxies, groups and chains as canonical pretty TOML suitable for clipboard copy.
pub fn export_proxies_batch(
    proxies: &[ProxyNode],
    proxy_groups: &[ProxyGroup],
    proxy_chains: &[ProxyChain],
) -> Result<String> {
    let payload = ProxiesBatch {
        proxies: proxies.to_vec(),
        proxy_groups: proxy_groups.to_vec(),
        proxy_chains: proxy_chains.to_vec(),
    };
    let text = toml::to_string_pretty(&payload).map_err(|_| anyhow!(Issue::TomlExport))?;
    ensure!(text.len() <= MAX_PROFILE_BYTES, Issue::ProfileSize);
    Ok(text)
}

fn deserialize_strict<'de, T: serde::Deserialize<'de>, D: serde::Deserializer<'de>>(
    de: D,
) -> Result<T> {
    let mut has_unknown = false;
    let value: T = serde_ignored::deserialize(de, |_| {
        has_unknown = true;
    })
    .map_err(|_| anyhow!(Issue::InvalidFields))?;
    ensure!(!has_unknown, Issue::InvalidFields);
    Ok(value)
}

/// Parse pasted routing rules from strict TOML, JSON object, or JSON array.
pub fn parse_rules_batch(raw: &str) -> Result<Vec<RoutingRule>> {
    let raw = check_size(raw)?.trim();
    ensure!(!raw.is_empty(), Issue::InvalidFields);
    let mut rules = if raw.starts_with('[') && !raw.starts_with("[[") {
        let mut de = serde_json::Deserializer::from_str(raw);
        let parsed: Vec<RoutingRule> = deserialize_strict(&mut de)?;
        de.end().map_err(|_| anyhow!(Issue::InvalidFields))?;
        parsed
    } else if raw.starts_with('{') {
        let mut de = serde_json::Deserializer::from_str(raw);
        let parsed: RulesBatch = deserialize_strict(&mut de)?;
        de.end().map_err(|_| anyhow!(Issue::InvalidFields))?;
        parsed.rules
    } else {
        deserialize_strict::<RulesBatch, _>(toml::Deserializer::new(raw))?.rules
    };
    ensure!(!rules.is_empty(), Issue::InvalidFields);
    for rule in &mut rules {
        rule.hit_count = 0;
    }
    Ok(rules)
}

/// Parse pasted proxy nodes, groups and chains from strict TOML, JSON object, or JSON array.
pub fn parse_proxies_batch(raw: &str) -> Result<ProxiesBatch> {
    let raw = check_size(raw)?.trim();
    ensure!(!raw.is_empty(), Issue::InvalidFields);
    let mut batch = if raw.starts_with('[') && !raw.starts_with("[[") {
        let mut de = serde_json::Deserializer::from_str(raw);
        let proxies: Vec<ProxyNode> = deserialize_strict(&mut de)?;
        de.end().map_err(|_| anyhow!(Issue::InvalidFields))?;
        ProxiesBatch {
            proxies,
            ..Default::default()
        }
    } else if raw.starts_with('{') {
        let mut de = serde_json::Deserializer::from_str(raw);
        let parsed: ProxiesBatch = deserialize_strict(&mut de)?;
        de.end().map_err(|_| anyhow!(Issue::InvalidFields))?;
        parsed
    } else {
        deserialize_strict::<ProxiesBatch, _>(toml::Deserializer::new(raw))?
    };
    ensure!(
        !batch.proxies.is_empty()
            || !batch.proxy_groups.is_empty()
            || !batch.proxy_chains.is_empty(),
        Issue::InvalidFields
    );
    for node in &mut batch.proxies {
        node.latency_ms = None;
        node.healthy = false;
    }
    for chain in &mut batch.proxy_chains {
        chain.latency_ms = None;
        chain.healthy = false;
    }
    Ok(batch)
}

/// Counts-only preview for rules (never leaks domains, paths, or match text).
pub fn summarize_rules_batch(rules: &[RoutingRule]) -> RulesBatchSummary {
    let groups: HashSet<&str> = rules.iter().filter_map(|r| r.group.as_deref()).collect();
    let tags: HashSet<String> = rules
        .iter()
        .flat_map(|r| r.tags.iter().map(|t| t.to_lowercase()))
        .collect();
    RulesBatchSummary {
        rules: rules.len(),
        groups: groups.len(),
        tags: tags.len(),
    }
}

/// Counts-only preview for proxies (never leaks hosts, usernames, or secrets).
pub fn summarize_proxies_batch(batch: &ProxiesBatch) -> ProxiesBatchSummary {
    ProxiesBatchSummary {
        nodes: batch.proxies.len(),
        groups: batch.proxy_groups.len(),
        chains: batch.proxy_chains.len(),
    }
}

/// Apply parsed rules onto `cfg`, validating the full resulting configuration.
pub fn apply_rules_batch(
    cfg: &mut AppConfig,
    mut imported: Vec<RoutingRule>,
    mode: BatchImportMode,
    gen_id: impl Fn(&str) -> String,
) -> Result<usize> {
    let count = imported.len();
    let mut next = cfg.clone();
    match mode {
        BatchImportMode::Replace => {
            ensure!(
                imported.iter().all(|r| r.id != DEFAULT_RULE_ID),
                Issue::RuleId
            );
            next.rules = imported;
            next.default_rule_priority = None;
        }
        BatchImportMode::Append => {
            let mut taken: HashSet<String> = next.rules.iter().map(|r| r.id.clone()).collect();
            let mut seen_batch = HashSet::with_capacity(imported.len());
            for rule in &mut imported {
                if rule.id.is_empty() || rule.id == DEFAULT_RULE_ID {
                    rule.id = fresh_unique(&mut taken, "rule", &gen_id);
                    continue;
                }
                if !seen_batch.insert(rule.id.clone()) {
                    return Err(anyhow!(Issue::RuleId));
                }
                if !taken.insert(rule.id.clone()) {
                    rule.id = fresh_unique(&mut taken, "rule", &gen_id);
                }
            }
            let existing = evaluation_order_with_default(&next.rules, next.default_rule_priority);
            let mut slots: Vec<Option<RoutingRule>> = std::mem::take(&mut next.rules)
                .into_iter()
                .map(Some)
                .collect();
            let mut combined = Vec::with_capacity(existing.len() + imported.len());
            let trailing_default = existing.last() == Some(&OrderEntry::Default);
            let insert_at = if trailing_default {
                existing.len() - 1
            } else {
                existing.len()
            };
            for entry in existing.into_iter().take(insert_at) {
                if let OrderEntry::Rule(i) = entry {
                    combined.push(OrderEntry::Rule(next.rules.len()));
                    next.rules.push(slots[i].take().expect("rule exists"));
                } else {
                    combined.push(OrderEntry::Default);
                }
            }
            for rule in imported {
                combined.push(OrderEntry::Rule(next.rules.len()));
                next.rules.push(rule);
            }
            if trailing_default {
                combined.push(OrderEntry::Default);
            }
            let total = combined.len();
            let mut next_default = None;
            let mut next_rules = Vec::with_capacity(next.rules.len());
            let mut rslots: Vec<Option<RoutingRule>> = std::mem::take(&mut next.rules)
                .into_iter()
                .map(Some)
                .collect();
            for (pos, entry) in combined.into_iter().enumerate() {
                let steps = total.saturating_sub(pos).min(i32::MAX as usize / 10);
                let prio = steps as i32 * 10;
                match entry {
                    OrderEntry::Rule(idx) => {
                        let mut rule = rslots[idx].take().expect("rule exists");
                        rule.priority = prio;
                        next_rules.push(rule);
                    }
                    OrderEntry::Default => {
                        next_default = if pos + 1 == total { None } else { Some(prio) };
                    }
                }
            }
            next.rules = next_rules;
            next.default_rule_priority = next_default;
        }
    }
    next.validate()?;
    *cfg = next;
    Ok(count)
}

/// Apply parsed proxies, groups and chains onto `cfg`, remapping colliding IDs
/// consistently during append and validating the full resulting configuration.
pub fn apply_proxies_batch(
    cfg: &mut AppConfig,
    mut imported: ProxiesBatch,
    mode: BatchImportMode,
    gen_id: impl Fn(&str) -> String,
) -> Result<usize> {
    let count = imported.proxies.len() + imported.proxy_groups.len() + imported.proxy_chains.len();
    let mut next = cfg.clone();
    match mode {
        BatchImportMode::Replace => {
            next.proxies = imported.proxies;
            next.proxy_groups = imported.proxy_groups;
            next.proxy_chains = imported.proxy_chains;
        }
        BatchImportMode::Append => {
            let mut taken: HashSet<String> = next
                .proxies
                .iter()
                .map(|n| n.id.clone())
                .chain(next.proxy_groups.iter().map(|g| g.id.clone()))
                .chain(next.proxy_chains.iter().map(|c| c.id.clone()))
                .collect();
            let mut seen_batch = HashSet::new();
            let mut remap: HashMap<String, String> = HashMap::new();
            let mut assign = |id: &mut String, prefix: &str, err: Issue| -> Result<()> {
                if !id.is_empty() && !seen_batch.insert(id.clone()) {
                    return Err(anyhow!(err));
                }
                if id.is_empty() || !taken.insert(id.clone()) {
                    let old = std::mem::take(id);
                    let new_id = fresh_unique(&mut taken, prefix, &gen_id);
                    if !old.is_empty() {
                        remap.insert(old, new_id.clone());
                    }
                    *id = new_id;
                }
                Ok(())
            };
            for node in &mut imported.proxies {
                assign(&mut node.id, "node", Issue::ProxyId)?;
            }
            for group in &mut imported.proxy_groups {
                assign(&mut group.id, "group", Issue::GroupId)?;
            }
            for chain in &mut imported.proxy_chains {
                assign(&mut chain.id, "chain", Issue::ChainId)?;
            }
            for group in &mut imported.proxy_groups {
                for m in &mut group.members {
                    if let Some(mapped) = remap.get(m.as_str()) {
                        *m = mapped.clone();
                    }
                }
                if let Some(sel) = &mut group.selected_member {
                    if let Some(mapped) = remap.get(sel.as_str()) {
                        *sel = mapped.clone();
                    }
                }
            }
            for chain in &mut imported.proxy_chains {
                for hop in &mut chain.hops {
                    if let Some(mapped) = remap.get(hop.as_str()) {
                        *hop = mapped.clone();
                    }
                }
            }
            next.proxies.extend(imported.proxies);
            next.proxy_groups.extend(imported.proxy_groups);
            next.proxy_chains.extend(imported.proxy_chains);
        }
    }
    next.validate()?;
    *cfg = next;
    Ok(count)
}

#[cfg(test)]
#[path = "batch_tests.rs"]
mod tests;
