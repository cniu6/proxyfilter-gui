//! Linux policy ownership. Install the route first and the capture rule last.
//! Teardown removes the exact rules we added, never an entire priority or table.
use anyhow::{ensure, Result};

#[cfg(test)]
mod tests;

pub(super) const MARK: u32 = 0x1898;
const DEFAULT_BASE: u32 = 1898;
const MAX_SLOT_PROBES: u32 = 64;

/// A `(table, keep_specific_pref, capture_pref)` triplet reserved for one TUN run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct PolicySlot {
    pub(super) table: u32,
    pub(super) keep_specific: u32,
    pub(super) capture: u32,
}

impl Default for PolicySlot {
    fn default() -> Self {
        Self {
            table: DEFAULT_BASE,
            keep_specific: DEFAULT_BASE,
            capture: DEFAULT_BASE + 1,
        }
    }
}

fn candidate_slots() -> impl Iterator<Item = PolicySlot> {
    (0..MAX_SLOT_PROBES).map(|offset| {
        let base = DEFAULT_BASE + offset * 2;
        PolicySlot {
            table: base,
            keep_specific: base,
            capture: base + 1,
        }
    })
}

#[cfg(test)]
fn plan(family: &str, name: &str) -> [Vec<String>; 3] {
    plan_for(family, name, PolicySlot::default())
}

fn plan_for(family: &str, name: &str, slot: PolicySlot) -> [Vec<String>; 3] {
    let mark = format!("{MARK:#x}");
    let table = slot.table.to_string();
    let keep = slot.keep_specific.to_string();
    let capture = slot.capture.to_string();
    [
        vec![
            family, "route", "add", "default", "dev", name, "table", &table,
        ],
        vec![
            family,
            "rule",
            "add",
            "pref",
            &keep,
            "lookup",
            "main",
            "suppress_prefixlength",
            "0",
        ],
        vec![
            family, "rule", "add", "pref", &capture, "not", "fwmark", &mark, "lookup", &table,
        ],
    ]
    .map(|args| args.into_iter().map(str::to_owned).collect())
}

#[cfg(test)]
fn available(rules: &str, routes: &str) -> bool {
    available_slot(rules, routes, PolicySlot::default())
}

fn available_slot(rules: &str, routes: &str, slot: PolicySlot) -> bool {
    let table = slot.table.to_string();
    let keep = slot.keep_specific.to_string();
    let capture = slot.capture.to_string();
    let contains = |text: &str, key: &str| {
        text.split_whitespace()
            .zip(text.split_whitespace().skip(1))
            .any(|(k, v)| k == key && v == table)
    };
    !rules.lines().any(|line| {
        line.trim()
            .split_once(':')
            .is_some_and(|(pref, _)| pref == keep || pref == capture)
    }) && !contains(rules, "lookup")
        && !contains(routes, "table")
}

/// Probe candidate slots starting with default `1898/1899` and pick the first
/// slot free across every `(rules, routes)` snapshot provided.
fn select_slot(snapshots: &[(&str, &str)]) -> Option<PolicySlot> {
    candidate_slots().find(|&slot| {
        snapshots
            .iter()
            .all(|(rules, routes)| available_slot(rules, routes, slot))
    })
}

#[cfg(test)]
fn stale_rules(rules: &str, routes: &str) -> Vec<Vec<String>> {
    stale_rules_for_slot(rules, routes, PolicySlot::default())
}

/// `ip rule del` arguments (without the family) for our own rules when `slot`'s
/// table has no route left, i.e. its device is gone. Rules with another
/// signature at our preferences are never returned.
fn stale_rules_for_slot(rules: &str, routes: &str, slot: PolicySlot) -> Vec<Vec<String>> {
    let table = slot.table.to_string();
    let keep_pref = slot.keep_specific.to_string();
    let capture_pref = slot.capture.to_string();
    let table_used = routes
        .split_whitespace()
        .zip(routes.split_whitespace().skip(1))
        .any(|(k, v)| k == "table" && v == table);
    if table_used {
        return Vec::new();
    }
    let mark = format!("{MARK:#x}");
    // `ip -N` prints the main table as its number, 254.
    let keep = |main: &'static str| ["from", "all", "lookup", main, "suppress_prefixlength", "0"];
    let capture = [
        "not",
        "from",
        "all",
        "fwmark",
        mark.as_str(),
        "lookup",
        table.as_str(),
    ];
    let mut out = Vec::new();
    for line in rules.lines() {
        let Some((pref, rest)) = line.trim().split_once(':') else {
            continue;
        };
        let fields: Vec<&str> = rest.split_whitespace().collect();
        if pref == keep_pref && (fields == keep("main") || fields == keep("254")) {
            out.push(
                [
                    "rule",
                    "del",
                    "pref",
                    keep_pref.as_str(),
                    "lookup",
                    "main",
                    "suppress_prefixlength",
                    "0",
                ]
                .map(str::to_owned)
                .to_vec(),
            );
        } else if pref == capture_pref && fields == capture {
            out.push(
                [
                    "rule",
                    "del",
                    "pref",
                    capture_pref.as_str(),
                    "not",
                    "fwmark",
                    mark.as_str(),
                    "lookup",
                    table.as_str(),
                ]
                .map(str::to_owned)
                .to_vec(),
            );
        }
    }
    out
}

fn read(family: &str, args: &[&str]) -> Result<String> {
    let out = crate::unix_command::system_tool(
        "ip",
        ["-N", family].into_iter().chain(args.iter().copied()),
        &[],
    )?;
    ensure!(out.status.success(), "无法核对 TUN 路由策略");
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// A killed instance leaves its two rules behind while the kernel drops its
/// device and with it every route of our table. Remove only those exact
/// rules, and only when our table is empty: a running instance keeps it.
/// Returns whether anything was removed.
pub(crate) fn reclaim(family: &str) -> Result<bool> {
    let rules = read(family, &["rule", "show"])?;
    let routes = read(family, &["route", "show", "table", "all"])?;
    let mut removed = false;
    for slot in candidate_slots() {
        for args in stale_rules_for_slot(&rules, &routes, slot) {
            match crate::unix_command::system_tool(
                "ip",
                std::iter::once(family).chain(args.iter().map(String::as_str)),
                &[],
            ) {
                Ok(out) if out.status.success() => removed = true,
                Ok(out) => tracing::warn!(
                    family,
                    args = ?args,
                    stderr = %String::from_utf8_lossy(&out.stderr).trim(),
                    "failed to remove stale TUN policy rule"
                ),
                Err(err) => tracing::warn!(
                    family,
                    args = ?args,
                    %err,
                    "failed to remove stale TUN policy rule"
                ),
            }
        }
    }
    if removed {
        tracing::warn!("removed TUN policy rules of an instance that did not stop cleanly");
    }
    Ok(removed)
}

/// Reclaim stale rules across `families`, select the first free policy slot
/// starting from default `1898/1899`, and validate IPv6 default-route readiness.
pub(super) fn preflight_for_families(families: &[&str]) -> Result<PolicySlot> {
    let mut snapshots = Vec::with_capacity(families.len());
    for &family in families {
        reclaim(family)?;
        let rules = read(family, &["rule", "show"])?;
        let routes = read(family, &["route", "show", "table", "all"])?;
        snapshots.push((rules, routes));
        if family == "-6" {
            let main = read(family, &["route", "show", "table", "main", "default"])?;
            ensure!(
                main.lines().any(|line| line.starts_with("default ")
                    && line.contains(" dev ")
                    && !line.contains(" linkdown")),
                "缺少可用的 IPv6 默认路由"
            );
        }
    }
    let refs: Vec<(&str, &str)> = snapshots
        .iter()
        .map(|(r, rt)| (r.as_str(), rt.as_str()))
        .collect();
    let slot =
        select_slot(&refs).ok_or_else(|| anyhow::anyhow!("TUN 路由表或策略优先级已被占用"))?;
    if slot != PolicySlot::default() {
        tracing::info!(
            table = slot.table,
            keep_pref = slot.keep_specific,
            capture_pref = slot.capture,
            "default TUN policy slot occupied; using fallback slot"
        );
    }
    Ok(slot)
}

#[derive(Default)]
pub(super) struct Policy {
    slot: PolicySlot,
    undo: Vec<Vec<String>>,
}

impl Policy {
    pub(super) fn with_slot(slot: PolicySlot) -> Self {
        Self {
            slot,
            undo: Vec::new(),
        }
    }

    pub(super) fn install(
        &mut self,
        family: &str,
        name: &str,
        mut run: impl FnMut(&[String]) -> Result<()>,
    ) -> Result<()> {
        for mut args in plan_for(family, name, self.slot) {
            run(&args)?;
            args[2] = "del".into();
            self.undo.push(args);
        }
        Ok(())
    }

    /// The `ip` arguments [`Self::rollback`] would run, in the same order.
    pub(super) fn undo_commands(&self) -> Vec<Vec<String>> {
        self.undo.iter().rev().cloned().collect()
    }

    pub(super) fn rollback(&mut self, mut run: impl FnMut(&[String]) -> Result<()>) {
        for args in self.undo.drain(..).rev() {
            if run(&args).is_err() {
                tracing::warn!("TUN policy cleanup failed");
            }
        }
    }
}
