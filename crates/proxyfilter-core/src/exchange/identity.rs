//! Foreign XML numbers and YAML positions are local to one file. They must
//! never become persistent keys for cumulative per-node usage or live probes.
use super::{AppConfig, ProxyNode, RuleAction, MAX_PROFILE_BYTES};
use crate::issue::Issue;
use anyhow::{anyhow, ensure, Context, Result};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};

fn identity(p: &ProxyNode) -> Result<String> {
    // Include the display name so that distinct aliases for one endpoint stay
    // distinct. Length-delimited fields avoid delimiter ambiguity, and a stable
    // digest keeps repeated references bounded even for long imported labels.
    let fields = (
        &p.name,
        p.host.to_ascii_lowercase(),
        p.port,
        p.protocol,
        &p.bind_nic_id,
    );
    let encoded = serde_json::to_vec(&fields).map_err(|_| anyhow!(Issue::ProxyIdentity))?;
    let hex: String = Sha256::digest(encoded)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    Ok(format!("route-{hex}"))
}

pub(super) fn reconcile(previous: &[ProxyNode], cfg: &mut AppConfig) -> Result<()> {
    let mut prior = HashMap::new();
    let mut occupied = HashSet::new();
    for p in previous {
        occupied.insert(p.id.as_str());
        // An ambiguous old identity has no safe owner, so allocate a fresh ID.
        prior
            .entry(identity(p)?)
            .and_modify(|slot| *slot = None)
            .or_insert(Some(p.id.as_str()));
    }
    let mut seen = HashSet::new();
    let mut remap = HashMap::new();
    for p in &mut cfg.proxies {
        let fingerprint = identity(p)?;
        ensure!(seen.insert(fingerprint.clone()), Issue::DuplicateProxy);
        let id = if let Some(Some(existing)) = prior.get(&fingerprint) {
            existing.to_string()
        } else {
            let mut id = fingerprint.clone();
            let mut suffix = 0usize;
            while occupied.contains(id.as_str()) {
                suffix += 1;
                id = format!("{fingerprint}-{suffix}");
            }
            id
        };
        let wire_id = std::mem::replace(&mut p.id, id);
        ensure!(
            remap.insert(wire_id, p.id.as_str()).is_none(),
            Issue::DuplicateNumber
        );
    }
    // Map by wire ID exactly once so a swap cannot rewrite A -> B -> A.
    let mut budget = MAX_PROFILE_BYTES;
    for action in std::iter::once(&mut cfg.default_action).chain(
        cfg.rules
            .iter_mut()
            .flat_map(|r| std::iter::once(&mut r.action).chain(r.udp_action.iter_mut())),
    ) {
        if let RuleAction::Proxy(id) = action {
            let mapped = remap.get(id).context(Issue::ImportReference)?;
            budget = budget
                .checked_sub(mapped.len())
                .context(Issue::ReferenceSize)?;
            *id = mapped.to_string();
        }
    }
    Ok(())
}
