//! Linux policy ownership. Install the route first and the capture rule last.
//! Teardown removes the exact rules we added, never an entire priority or table.
use anyhow::{ensure, Result};

#[cfg(test)]
mod tests;

pub(super) const MARK: u32 = 0x1898;
const TABLE: &str = "1898";
const KEEP_SPECIFIC: &str = "1898";
const CAPTURE: &str = "1899";

fn plan(family: &str, name: &str) -> [Vec<String>; 3] {
    let mark = format!("{MARK:#x}");
    [
        vec![
            family, "route", "add", "default", "dev", name, "table", TABLE,
        ],
        vec![
            family,
            "rule",
            "add",
            "pref",
            KEEP_SPECIFIC,
            "lookup",
            "main",
            "suppress_prefixlength",
            "0",
        ],
        vec![
            family, "rule", "add", "pref", CAPTURE, "not", "fwmark", &mark, "lookup", TABLE,
        ],
    ]
    .map(|args| args.into_iter().map(str::to_owned).collect())
}

fn available(rules: &str, routes: &str) -> bool {
    let contains = |text: &str, key: &str| {
        text.split_whitespace()
            .zip(text.split_whitespace().skip(1))
            .any(|(k, v)| k == key && v == TABLE)
    };
    !rules.lines().any(|line| {
        line.trim()
            .split_once(':')
            .is_some_and(|(pref, _)| matches!(pref, KEEP_SPECIFIC | CAPTURE))
    }) && !contains(rules, "lookup")
        && !contains(routes, "table")
}

/// `ip rule del` arguments (without the family) for our own rules when our
/// table has no route left, i.e. its device is gone. Rules with another
/// signature at our preferences are never returned.
fn stale_rules(rules: &str, routes: &str) -> Vec<Vec<String>> {
    let table_used = routes
        .split_whitespace()
        .zip(routes.split_whitespace().skip(1))
        .any(|(k, v)| k == "table" && v == TABLE);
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
        TABLE,
    ];
    let mut out = Vec::new();
    for line in rules.lines() {
        let Some((pref, rest)) = line.trim().split_once(':') else {
            continue;
        };
        let fields: Vec<&str> = rest.split_whitespace().collect();
        if pref == KEEP_SPECIFIC && (fields == keep("main") || fields == keep("254")) {
            out.push(
                [
                    "rule",
                    "del",
                    "pref",
                    KEEP_SPECIFIC,
                    "lookup",
                    "main",
                    "suppress_prefixlength",
                    "0",
                ]
                .map(str::to_owned)
                .to_vec(),
            );
        } else if pref == CAPTURE && fields == capture {
            out.push(
                [
                    "rule",
                    "del",
                    "pref",
                    CAPTURE,
                    "not",
                    "fwmark",
                    mark.as_str(),
                    "lookup",
                    TABLE,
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
    let stale = stale_rules(&rules, &routes);
    let mut removed = false;
    for args in &stale {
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
    if removed {
        tracing::warn!("removed TUN policy rules of an instance that did not stop cleanly");
    }
    Ok(removed)
}

/// Reject an occupied preference or table before making any changes. Looking at
/// all tables also works when our table has never existed on this machine.
pub(super) fn preflight(family: &str) -> Result<()> {
    reclaim(family)?;
    let rules = read(family, &["rule", "show"])?;
    let routes = read(family, &["route", "show", "table", "all"])?;
    ensure!(available(&rules, &routes), "TUN 路由表或策略优先级已被占用");
    if family == "-6" {
        let main = read(family, &["route", "show", "table", "main", "default"])?;
        ensure!(
            main.lines().any(|line| line.starts_with("default ")
                && line.contains(" dev ")
                && !line.contains(" linkdown")),
            "缺少可用的 IPv6 默认路由"
        );
    }
    Ok(())
}

#[derive(Default)]
pub(super) struct Policy {
    undo: Vec<Vec<String>>,
}

impl Policy {
    pub(super) fn install(
        &mut self,
        family: &str,
        name: &str,
        mut run: impl FnMut(&[String]) -> Result<()>,
    ) -> Result<()> {
        for mut args in plan(family, name) {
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
