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

/// Reject an occupied preference or table before making any changes. Looking at
/// all tables also works when our table has never existed on this machine.
pub(super) fn preflight(family: &str) -> Result<()> {
    let read = |args: &[&str]| -> Result<String> {
        let out = crate::unix_command::system_tool(
            "ip",
            ["-N", family].into_iter().chain(args.iter().copied()),
            &[],
        )?;
        ensure!(out.status.success(), "无法核对 TUN 路由策略");
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    };
    let rules = read(&["rule", "show"])?;
    let routes = read(&["route", "show", "table", "all"])?;
    ensure!(available(&rules, &routes), "TUN 路由表或策略优先级已被占用");
    if family == "-6" {
        let main = read(&["route", "show", "table", "main", "default"])?;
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

    pub(super) fn rollback(&mut self, mut run: impl FnMut(&[String]) -> Result<()>) {
        for args in self.undo.drain(..).rev() {
            if run(&args).is_err() {
                tracing::warn!("TUN policy cleanup failed");
            }
        }
    }
}
