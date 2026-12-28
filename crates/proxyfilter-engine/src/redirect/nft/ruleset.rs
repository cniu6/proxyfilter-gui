//! The nftables table and policy routes behind the Linux redirect engine.
//!
//! Locally started TCP is NAT-redirected to our loopback listeners; UDP is
//! marked, looped back through `lo` by a policy route and handed to our
//! TPROXY sockets. Our own sockets carry [`BYPASS_MARK`] and are never caught.

use crate::redirect::cmd;
use anyhow::{ensure, Result};

/// Name of our nftables table (family `inet`).
pub(crate) const TABLE: &str = "proxyfilter";
/// Mark on our own upstream and reply sockets; the TUN engine uses the same one.
pub(crate) const BYPASS_MARK: u32 = 0x1898;
/// Mark that sends app UDP through the local-delivery table.
pub(crate) const UDP_MARK: u32 = 0x1897;
/// Policy routing table and rule preference for marked UDP.
pub(crate) const ROUTE_TABLE: u32 = 1897;
pub(crate) const RULE_PREF: u32 = 1897;

/// The names and numbers one engine's nftables setup occupies.
pub(crate) struct Entries {
    pub table: &'static str,
    pub route_table: u32,
    pub pref: u32,
    pub mark: u32,
}

pub(crate) const ENTRIES: Entries = Entries {
    table: TABLE,
    route_table: ROUTE_TABLE,
    pref: RULE_PREF,
    mark: UDP_MARK,
};

/// Ports of the four loopback sockets the rules point at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Ports {
    pub tcp4: u16,
    pub tcp6: Option<u16>,
    pub udp4: u16,
    pub udp6: Option<u16>,
}

/// Destinations that are never redirected: this host, link-local, multicast
/// and broadcast. Other LAN addresses follow the rules like any destination.
const SKIP4: &str = "0.0.0.0/8, 127.0.0.0/8, 169.254.0.0/16, 224.0.0.0/4, 255.255.255.255";
const SKIP6: &str = "::, ::1, fe80::/10, ff00::/8";

/// The whole table as one atomic `nft -f` script.
pub(crate) fn script(ports: Ports) -> String {
    let mut tcp = format!(
        "    meta nfproto ipv4 meta l4proto tcp redirect to :{}\n",
        ports.tcp4
    );
    if let Some(p) = ports.tcp6 {
        tcp += &format!("    meta nfproto ipv6 meta l4proto tcp redirect to :{p}\n");
    }
    let mut tproxy = format!(
        "    meta nfproto ipv4 meta l4proto udp meta mark {UDP_MARK:#x} tproxy ip to 127.0.0.1:{} accept\n",
        ports.udp4
    );
    if let Some(p) = ports.udp6 {
        tproxy += &format!(
            "    meta nfproto ipv6 meta l4proto udp meta mark {UDP_MARK:#x} tproxy ip6 to [::1]:{p} accept\n"
        );
    }
    // Never alter IPv6 packet marks if only the IPv4 UDP socket is available.
    let udp_family = if ports.udp6.is_none() {
        "meta nfproto ipv4 "
    } else {
        ""
    };
    let skip = format!(
        "    meta mark {BYPASS_MARK:#x} return\n    \
         ip daddr {{ {SKIP4} }} return\n    \
         ip6 daddr {{ {SKIP6} }} return\n    \
         fib daddr type {{ local, broadcast, multicast }} return\n"
    );
    format!(
        "create table inet {TABLE}\n\
         table inet {TABLE} {{\n  \
         chain nat_out {{\n    type nat hook output priority -100; policy accept;\n{skip}{tcp}  }}\n  \
         chain mark_out {{\n    type route hook output priority -150; policy accept;\n{skip}    \
         {udp_family}meta l4proto udp meta mark set {UDP_MARK:#x}\n  }}\n  \
         chain divert {{\n    type filter hook prerouting priority -150; policy accept;\n    \
         iifname != \"lo\" return\n{tproxy}  }}\n}}\n"
    )
}

/// One successfully added kernel entry, with the exact command that removes it.
/// Storing owned arguments avoids reparsing a rendered command during teardown.
struct Undo {
    bin: &'static str,
    args: Vec<String>,
}

/// Undo list of one installation, in the order its entries were added.
#[derive(Default)]
pub(crate) struct Installed(Vec<Undo>);

impl Installed {
    pub(crate) fn record(&mut self, bin: &'static str, args: &[&str]) {
        self.0.push(Undo {
            bin,
            args: args.iter().map(|a| (*a).to_owned()).collect(),
        });
    }

    /// The undo commands, newest first, with each program resolved to an
    /// absolute path, for the watcher that runs them if this process dies.
    pub(crate) fn undo_commands(&self) -> Vec<(std::path::PathBuf, Vec<String>)> {
        self.0
            .iter()
            .rev()
            .filter_map(|undo| {
                let bin = crate::os_compat::find_in_path(undo.bin)?;
                Some((bin, undo.args.clone()))
            })
            .collect()
    }

    /// Attempt every undo, newest first. Surface incomplete cleanup without
    /// including the user's network settings or command output in diagnostics.
    pub(crate) fn stop(
        &mut self,
        mut run: impl FnMut(&str, &[&str]) -> Result<String>,
    ) -> Result<()> {
        let mut complete = true;
        for undo in self.0.drain(..).rev() {
            let args: Vec<&str> = undo.args.iter().map(String::as_str).collect();
            complete &= run(undo.bin, &args).is_ok();
        }
        ensure!(
            complete,
            "未能完整撤销 nftables 设置 / Incomplete nftables cleanup"
        );
        Ok(())
    }
}

/// Refuse to start if our table or reserved routing entries already exist,
/// then add only the entries we own. A partial failure undoes exactly those
/// entries, newest first. No pre-existing configuration is touched.
pub(crate) fn install(ports: Ports) -> Result<Installed> {
    install_with(cmd::run_with_input, ports)
}

pub(crate) fn preflight(
    entries: &Entries,
    mut run: impl FnMut(&str, &[&str]) -> Result<String>,
    families: &[&str],
) -> Result<()> {
    let name = entries.table;
    let tables = run("nft", &["list", "tables"])?;
    ensure!(
        !tables.lines().any(|line| {
            let fields: Vec<&str> = line.split_whitespace().collect();
            fields.get(1) == Some(&"inet") && fields.get(2) == Some(&name)
        }),
        "inet {name} 表已存在，拒绝接管 / table already exists; refusing to take over"
    );
    let pref = entries.pref.to_string();
    let table = entries.route_table.to_string();
    for &family in families {
        // `-N` keeps kernel output numeric. Read all rules and all routes:
        // asking for a table that does not exist yet can fail with exit 2,
        // while other owners may use a different preference for the same table.
        let rules = run("ip", &["-N", family, "rule", "show"])?;
        ensure!(
            !rules.lines().any(|line| {
                let fields: Vec<&str> = line.split_whitespace().collect();
                let first = fields.first().copied().unwrap_or_default();
                first == format!("{pref}:")
                    || fields
                        .windows(2)
                        .any(|pair| pair[0] == "lookup" && pair[1] == table)
            }),
            "策略路由优先级 {pref} 或表 {table} 已被占用 / rule preference or table is in use"
        );
        let routes = run("ip", &["-N", family, "route", "show", "table", "all"])?;
        ensure!(
            !routes.lines().any(|line| {
                line.split_whitespace()
                    .collect::<Vec<_>>()
                    .windows(2)
                    .any(|pair| pair[0] == "table" && pair[1] == table)
            }),
            "路由表 {table} 已有路由，拒绝接管 / route table is in use"
        );
    }
    Ok(())
}

fn install_with(
    mut run: impl FnMut(&str, &[&str], &str) -> Result<String>,
    ports: Ports,
) -> Result<Installed> {
    preflight(&ENTRIES, |bin, args| run(bin, args, ""), &families(ports))?;
    let table = ROUTE_TABLE.to_string();
    let pref = RULE_PREF.to_string();
    let mark = format!("{UDP_MARK:#x}");
    let mut installed = Installed::default();
    let result: Result<()> = (|| {
        run("nft", &["-f", "-"], &script(ports))?;
        installed.record("nft", &["delete", "table", "inet", TABLE]);
        for family in families(ports) {
            let mut route = [
                family, "route", "add", "local", "default", "dev", "lo", "table", &table,
            ];
            run("ip", &route, "")?;
            route[2] = "del";
            installed.record("ip", &route);
            let mut rule = [
                family, "rule", "add", "pref", &pref, "fwmark", &mark, "lookup", &table,
            ];
            run("ip", &rule, "")?;
            rule[2] = "del";
            installed.record("ip", &rule);
        }
        Ok(())
    })();
    if let Err(err) = result {
        if let Err(rollback_err) = installed.stop(|bin, args| run(bin, args, "")) {
            return Err(err.context(format!("nft ruleset rollback failed: {rollback_err:#}")));
        }
        return Err(err);
    }
    Ok(installed)
}

/// Whether our table is present, for tests and diagnostics.
#[allow(dead_code)]
pub(crate) fn installed() -> bool {
    cmd::run("nft", &["list", "table", "inet", TABLE]).is_ok()
}

fn families(ports: Ports) -> Vec<&'static str> {
    if ports.udp6.is_some() {
        vec!["-4", "-6"]
    } else {
        vec!["-4"]
    }
}

#[cfg(test)]
mod tests;
