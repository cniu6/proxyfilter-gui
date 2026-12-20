//! Linux backend: cgroup v2 + nftables (iptables fallback) fwmark, `ip rule`
//! and one routing table per NIC.
//!
//! Limits (also in docs): only sockets created *after* a process joined the
//! group are matched (the kernel tags a socket's cgroup at creation), a
//! process manager may move a process back, and a process that is not found by
//! the resolver is only picked up by the next poll.

use super::*;
use anyhow::{bail, Context, Result};
use std::collections::BTreeMap;

pub fn cgroup_path(cg: &str) -> String {
    format!("{CGROUP_DIR}/{cg}")
}

fn procs_file(dir: &str) -> String {
    format!("{CGROUP_ROOT}/{dir}/cgroup.procs")
}

fn hex_mark(mark: u32) -> String {
    format!("0x{mark:08x}")
}

fn argv(parts: &[&str]) -> Vec<String> {
    parts.iter().map(|s| (*s).to_owned()).collect()
}

/// Default route + fwmark rule for every family the NIC can carry.
pub fn nic_route_steps(nic: &NicRoute) -> Vec<Reversible> {
    let table = nic.table.to_string();
    let pref = nic.pref.to_string();
    let mark = hex_mark(nic.mark);
    let mut out = Vec::new();
    for (flag, usable, gw) in [
        ("-4", nic.has4, nic.gw4.map(|g| g.to_string())),
        ("-6", nic.has6, nic.gw6.map(|g| g.to_string())),
    ] {
        if !usable {
            continue;
        }
        let route = |verb: &str| {
            let mut v = argv(&["ip", flag, "route", verb, "default"]);
            if let Some(g) = &gw {
                v.extend(["via".to_owned(), g.clone()]);
            }
            v.extend([
                "dev".into(),
                nic.if_name.clone(),
                "table".into(),
                table.clone(),
            ]);
            Step::Cmd {
                argv: v,
                stdin: None,
            }
        };
        out.push(Reversible {
            forward: route("add"),
            undo: route("del"),
        });
        let rule = |verb: &str| Step::Cmd {
            argv: argv(&[
                "ip", flag, "rule", verb, "pref", &pref, "fwmark", &mark, "lookup", &table,
            ]),
            stdin: None,
        };
        out.push(Reversible {
            forward: rule("add"),
            undo: rule("del"),
        });
    }
    out
}

fn l4_text(sel: &Selector) -> String {
    let proto = match sel.protocol {
        TransportProtocol::Tcp => Some("tcp"),
        TransportProtocol::Udp => Some("udp"),
        _ => None,
    };
    match (proto, sel.ports.is_empty()) {
        (Some(p), true) => format!("meta l4proto {p} "),
        (Some(p), false) => format!("{p} dport {{ {} }} ", port_list(&sel.ports)),
        (None, true) => String::new(),
        (None, false) => format!(
            "meta l4proto {{ tcp, udp }} th dport {{ {} }} ",
            port_list(&sel.ports)
        ),
    }
}

/// Families a selector spans: (is_v6, destination prefixes).
fn families(sel: &Selector) -> Vec<(bool, &[IpNet])> {
    match (sel.v4.is_empty(), sel.v6.is_empty()) {
        (true, true) => vec![(false, &[][..]), (true, &[][..])],
        (v4_empty, v6_empty) => {
            let mut f = Vec::new();
            if !v4_empty {
                f.push((false, &sel.v4[..]));
            }
            if !v6_empty {
                f.push((true, &sel.v6[..]));
            }
            f
        }
    }
}

fn family_usable(plan: &Plan, sel: &Selector, v6: bool) -> Option<usize> {
    match sel.action {
        SelAction::Mark(k)
            if (if v6 {
                plan.nics[k].has6
            } else {
                plan.nics[k].has4
            }) =>
        {
            Some(k)
        }
        _ => None,
    }
}

/// The complete nft ruleset in the owned `inet` table. One `nft -f -` call
/// applies it atomically.
pub fn nft_script(plan: &Plan) -> String {
    let mut out = format!("table inet {NFT_TABLE} {{\n\tchain output {{\n");
    // Priority -145 orders cleanly after redirect's mark_out (-150) and still
    // precedes the kernel reroute check on the OUTPUT route hook.
    out.push_str("\t\ttype route hook output priority -145; policy accept;\n");
    out.push_str(&format!(
        "\t\tmeta mark {} return\n",
        hex_mark(TUN_BYPASS_MARK)
    ));
    out.push_str("\t\tfib daddr type { local, broadcast, multicast } return\n");
    for sel in &plan.selectors {
        for (v6, nets) in families(sel) {
            let mut line = String::from("\t\t");
            if let Some(cg) = &sel.cgroup {
                line.push_str(&format!("socket cgroupv2 level 2 \"{}\" ", cgroup_path(cg)));
            }
            if let Some(uid) = sel.uid {
                line.push_str(&format!("meta skuid {uid} "));
            }
            line.push_str(if v6 {
                "meta nfproto ipv6 "
            } else {
                "meta nfproto ipv4 "
            });
            if !nets.is_empty() {
                line.push_str(&format!(
                    "{} daddr {{ {} }} ",
                    if v6 { "ip6" } else { "ip" },
                    addr_list(nets)
                ));
            }
            line.push_str(&l4_text(sel));
            match family_usable(plan, sel, v6) {
                Some(k) => line.push_str(&format!(
                    "meta mark set {} accept",
                    hex_mark(plan.nics[k].mark)
                )),
                None => line.push_str("drop"),
            }
            line.push('\n');
            out.push_str(&line);
        }
    }
    out.push_str("\t}\n\tchain postrouting {\n");
    out.push_str("\t\ttype nat hook postrouting priority srcnat; policy accept;\n");
    for nic in &plan.nics {
        if nic.has4 {
            out.push_str(&format!(
                "\t\tmeta nfproto ipv4 meta mark {} oifname \"{}\" masquerade\n",
                hex_mark(nic.mark),
                nic.if_name
            ));
        }
        if nic.has6 {
            out.push_str(&format!(
                "\t\tmeta nfproto ipv6 meta mark {} oifname \"{}\" masquerade\n",
                hex_mark(nic.mark),
                nic.if_name
            ));
        }
    }
    out.push_str("\t}\n}\n");
    out
}

/// iptables rule bodies (after `-A <chain>`) for one selector and family.
pub fn iptables_rules(plan: &Plan, sel: &Selector, v6: bool, nets: &[IpNet]) -> Vec<Vec<String>> {
    let mut base: Vec<String> = Vec::new();
    if let Some(cg) = &sel.cgroup {
        base.extend(argv(&["-m", "cgroup", "--path", &cgroup_path(cg)]));
    }
    if let Some(uid) = sel.uid {
        base.extend(argv(&["-m", "owner", "--uid-owner", &uid.to_string()]));
    }
    if !nets.is_empty() {
        base.extend([
            "-d".into(),
            nets.iter()
                .map(|n| n.to_string())
                .collect::<Vec<_>>()
                .join(","),
        ]);
    }
    let verdict: Vec<String> = match family_usable(plan, sel, v6) {
        Some(k) => argv(&["-j", "MARK", "--set-mark", &hex_mark(plan.nics[k].mark)]),
        None => argv(&["-j", "DROP"]),
    };
    let protos: Vec<&str> = match sel.protocol {
        TransportProtocol::Tcp => vec!["tcp"],
        TransportProtocol::Udp => vec!["udp"],
        _ if sel.ports.is_empty() => vec![],
        _ => vec!["tcp", "udp"],
    };
    let ports = sel
        .ports
        .iter()
        .map(|(a, b)| {
            if a == b {
                a.to_string()
            } else {
                format!("{a}:{b}")
            }
        })
        .collect::<Vec<_>>()
        .join(",");
    let build = |proto: Option<&str>| {
        let mut r = base.clone();
        if let Some(p) = proto {
            r.extend(argv(&["-p", p]));
            if !sel.ports.is_empty() {
                r.extend(argv(&["-m", "multiport", "--dports", &ports]));
            }
        }
        r.extend(verdict.clone());
        r
    };
    if protos.is_empty() {
        vec![build(None)]
    } else {
        protos.into_iter().map(|p| build(Some(p))).collect()
    }
}

/// Full iptables/ip6tables plan for one tool (`iptables` or `ip6tables`).
pub fn iptables_steps(plan: &Plan, v6: bool) -> Vec<Reversible> {
    let tool = if v6 { "ip6tables" } else { "iptables" };
    let mut out = Vec::new();
    let t = |table: &str, rest: &[String]| {
        let mut v = argv(&[tool, "-t", table]);
        v.extend(rest.iter().cloned());
        Step::Cmd {
            argv: v,
            stdin: None,
        }
    };
    let s = |parts: &[&str]| parts.iter().map(|p| (*p).to_owned()).collect::<Vec<_>>();
    out.push(Reversible {
        forward: t("mangle", &s(&["-N", IPT_MANGLE_CHAIN])),
        undo: t("mangle", &s(&["-X", IPT_MANGLE_CHAIN])),
    });
    let bypass_mark = hex_mark(TUN_BYPASS_MARK);
    let mut skips: Vec<Vec<String>> = vec![
        s(&["-m", "mark", "--mark", &bypass_mark, "-j", "RETURN"]),
        s(&["-m", "addrtype", "--dst-type", "LOCAL", "-j", "RETURN"]),
    ];
    // ip6tables has no BROADCAST address type.
    if !v6 {
        skips.push(s(&[
            "-m",
            "addrtype",
            "--dst-type",
            "BROADCAST",
            "-j",
            "RETURN",
        ]));
    }
    skips.push(s(&[
        "-m",
        "addrtype",
        "--dst-type",
        "MULTICAST",
        "-j",
        "RETURN",
    ]));
    for body in skips {
        let mut add = s(&["-A", IPT_MANGLE_CHAIN]);
        let mut del = s(&["-D", IPT_MANGLE_CHAIN]);
        add.extend(body.iter().cloned());
        del.extend(body);
        out.push(Reversible {
            forward: t("mangle", &add),
            undo: t("mangle", &del),
        });
    }
    for sel in &plan.selectors {
        for (is_v6, nets) in families(sel) {
            if is_v6 != v6 {
                continue;
            }
            for body in iptables_rules(plan, sel, v6, nets) {
                let mut add = s(&["-A", IPT_MANGLE_CHAIN]);
                let mut del = s(&["-D", IPT_MANGLE_CHAIN]);
                add.extend(body.iter().cloned());
                del.extend(body);
                out.push(Reversible {
                    forward: t("mangle", &add),
                    undo: t("mangle", &del),
                });
            }
        }
    }
    out.push(Reversible {
        forward: t("mangle", &s(&["-I", "OUTPUT", "1", "-j", IPT_MANGLE_CHAIN])),
        undo: t("mangle", &s(&["-D", "OUTPUT", "-j", IPT_MANGLE_CHAIN])),
    });
    let nat_nics: Vec<&NicRoute> = plan
        .nics
        .iter()
        .filter(|n| if v6 { n.has6 } else { n.has4 })
        .collect();
    if !nat_nics.is_empty() {
        out.push(Reversible {
            forward: t("nat", &s(&["-N", IPT_NAT_CHAIN])),
            undo: t("nat", &s(&["-X", IPT_NAT_CHAIN])),
        });
        for nic in nat_nics {
            let body = s(&[
                "-m",
                "mark",
                "--mark",
                &hex_mark(nic.mark),
                "-o",
                &nic.if_name,
                "-j",
                "MASQUERADE",
            ]);
            let mut add = s(&["-A", IPT_NAT_CHAIN]);
            let mut del = s(&["-D", IPT_NAT_CHAIN]);
            add.extend(body.iter().cloned());
            del.extend(body);
            out.push(Reversible {
                forward: t("nat", &add),
                undo: t("nat", &del),
            });
        }
        out.push(Reversible {
            forward: t("nat", &s(&["-I", "POSTROUTING", "1", "-j", IPT_NAT_CHAIN])),
            undo: t("nat", &s(&["-D", "POSTROUTING", "-j", IPT_NAT_CHAIN])),
        });
    }
    out
}

pub fn move_step(cg: &str, pid: u32) -> Reversible {
    Reversible {
        forward: Step::Write {
            path: procs_file(&cgroup_path(cg)),
            text: pid.to_string(),
        },
        // Back to the root group; a vanished pid simply fails and is reported.
        undo: Step::Write {
            path: format!("{CGROUP_ROOT}/cgroup.procs"),
            text: pid.to_string(),
        },
    }
}

/// Removes anything a crashed earlier run left, recognised only by our table
/// name, chain names, number ranges and cgroup directory. Safe to repeat.
pub fn cleanup_leftovers(host: &dyn HostOps) -> Vec<String> {
    let mut notes = Vec::new();
    let run = |a: &[&str]| host.run(&argv(a), None);
    if run(&["nft", "list", "table", "inet", NFT_TABLE]).is_ok_and(|o| o.ok()) {
        match run(&["nft", "delete", "table", "inet", NFT_TABLE]) {
            Ok(o) if o.ok() => notes.push(format!("removed leftover nft table {NFT_TABLE}")),
            _ => notes.push(format!("could not remove leftover nft table {NFT_TABLE}")),
        }
    }
    for tool in ["iptables", "ip6tables"] {
        for (table, chain, parent) in [
            ("mangle", IPT_MANGLE_CHAIN, "OUTPUT"),
            ("nat", IPT_NAT_CHAIN, "POSTROUTING"),
        ] {
            if run(&[tool, "-t", table, "-S", chain]).is_ok_and(|o| o.ok()) {
                let _ = run(&[tool, "-t", table, "-D", parent, "-j", chain]);
                let _ = run(&[tool, "-t", table, "-F", chain]);
                let _ = run(&[tool, "-t", table, "-X", chain]);
                notes.push(format!("removed leftover {tool} chain {chain}"));
            }
        }
    }
    for flag in ["-4", "-6"] {
        let Ok(out) = run(&["ip", flag, "rule", "show"]) else {
            continue;
        };
        for (pref, mark, table) in out.stdout.lines().filter_map(parse_rule_line) {
            if !is_our_rule(pref, mark, table) {
                continue;
            }
            let (p, m, t) = (pref.to_string(), hex_mark(mark), table.to_string());
            let _ = run(&[
                "ip", flag, "rule", "del", "pref", &p, "fwmark", &m, "lookup", &t,
            ]);
            let _ = run(&["ip", flag, "route", "flush", "table", &t]);
            notes.push(format!("removed leftover {flag} rule pref {pref}"));
        }
    }
    let root = format!("{CGROUP_ROOT}/{CGROUP_DIR}");
    if let Ok(children) = host.list_dirs(&root) {
        for child in children {
            let dir = format!("{root}/{child}");
            if let Ok(pids) = host.read(&format!("{dir}/cgroup.procs")) {
                for pid in pids.split_whitespace() {
                    let _ = host.write(&format!("{CGROUP_ROOT}/cgroup.procs"), pid);
                }
            }
            let _ = host.rmdir(&dir);
        }
        let _ = host.rmdir(&root);
        notes.push("removed leftover cgroup directory".to_owned());
    }
    notes
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Backend {
    Nft,
    Iptables,
}

pub struct LinuxIndependentNic<H: HostOps> {
    host: H,
    journal: Journal,
    plan: Plan,
    moved: BTreeMap<String, BTreeSet<u32>>,
    statuses: Vec<RuleStatus>,
    self_pid: u32,
}

impl<H: HostOps> LinuxIndependentNic<H> {
    pub fn new(host: H, self_pid: u32) -> Self {
        Self {
            host,
            journal: Journal::default(),
            plan: Plan::default(),
            moved: BTreeMap::new(),
            statuses: Vec::new(),
            self_pid,
        }
    }

    pub fn host(&self) -> &H {
        &self.host
    }

    pub fn backend(&self) -> Result<Backend> {
        let ok = |a: &[&str]| self.host.run(&argv(a), None).is_ok_and(|o| o.ok());
        if ok(&["nft", "--version"]) {
            Ok(Backend::Nft)
        } else if ok(&["iptables", "--version"]) {
            Ok(Backend::Iptables)
        } else {
            bail!("neither nft nor iptables is available")
        }
    }

    fn install_iptables(&mut self, plan: &Plan) -> Result<()> {
        let needs_v6 = plan
            .selectors
            .iter()
            .any(|sel| families(sel).iter().any(|(is_v6, _)| *is_v6));
        for v6 in [false, true] {
            if v6
                && !self
                    .host
                    .run(&argv(&["ip6tables", "--version"]), None)
                    .is_ok_and(|o| o.ok())
            {
                if needs_v6 {
                    bail!("ip6tables is required for IPv6 selectors or fail-closed IPv6 drop");
                }
                continue;
            }
            for step in iptables_steps(plan, v6) {
                self.journal.exec(&self.host, step)?;
            }
        }
        Ok(())
    }

    /// Move all currently live PIDs (including inherited children) out of every
    /// owned cgroup back to the root cgroup before `rmdir` runs.
    fn drain_owned_cgroups(&self) -> Vec<String> {
        let mut cgroups: BTreeSet<String> = self
            .plan
            .selectors
            .iter()
            .filter_map(|s| s.cgroup.clone())
            .collect();
        cgroups.extend(self.moved.keys().cloned());
        let root_procs = format!("{CGROUP_ROOT}/cgroup.procs");
        let mut notes = Vec::new();
        for cg in cgroups {
            let pfile = procs_file(&cgroup_path(&cg));
            let Ok(text) = self.host.read(&pfile) else {
                continue;
            };
            for pid in text.split_whitespace() {
                if let Err(err) = self.host.write(&root_procs, pid) {
                    notes.push(format!("could not restore pid {pid} from {cg}: {err}"));
                }
            }
        }
        notes
    }

    fn install(&mut self, plan: &Plan, procs: &[ProcLite]) -> Result<()> {
        let backend = self.backend()?;
        for nic in &plan.nics {
            for step in nic_route_steps(nic) {
                self.journal.exec(&self.host, step)?;
            }
        }
        let root = format!("{CGROUP_ROOT}/{CGROUP_DIR}");
        let cgroups: Vec<&String> = plan
            .selectors
            .iter()
            .filter_map(|s| s.cgroup.as_ref())
            .collect();
        if !cgroups.is_empty() {
            self.journal.exec(
                &self.host,
                Reversible {
                    forward: Step::Mkdir(root.clone()),
                    undo: Step::Rmdir(root.clone()),
                },
            )?;
            for cg in &cgroups {
                let dir = format!("{root}/{cg}");
                self.journal.exec(
                    &self.host,
                    Reversible {
                        forward: Step::Mkdir(dir.clone()),
                        undo: Step::Rmdir(dir),
                    },
                )?;
            }
        }
        match backend {
            Backend::Nft => {
                let res = self.journal.exec(
                    &self.host,
                    Reversible {
                        forward: Step::cmd_stdin(&["nft", "-f", "-"], nft_script(plan)),
                        undo: Step::cmd(&["nft", "delete", "table", "inet", NFT_TABLE]),
                    },
                );
                if let Err(nft_err) = res {
                    let has_iptables = self
                        .host
                        .run(&argv(&["iptables", "--version"]), None)
                        .is_ok_and(|o| o.ok());
                    // Atomic `nft -f -` leaves no partial table; kernels without
                    // CONFIG_NFT_SOCKET (e.g. WSL2 6.18) still support xt_cgroup.
                    if !cgroups.is_empty() && has_iptables {
                        tracing::warn!(
                            err = %nft_err,
                            "nftables ruleset failed; falling back to iptables"
                        );
                        self.install_iptables(plan)?;
                    } else {
                        return Err(nft_err);
                    }
                }
            }
            Backend::Iptables => self.install_iptables(plan)?,
        }
        self.plan = plan.clone();
        self.refresh_pids(procs);
        Ok(())
    }

    /// Attaches newly started matching processes and prunes exited or reused
    /// ones. Cheap enough to poll every couple of seconds. Returns how many
    /// processes joined a group.
    pub fn refresh_pids(&mut self, procs: &[ProcLite]) -> usize {
        // Drop exited PIDs (or PIDs reused by another binary) so status flips
        // back to Pending and a future PID reuse is never skipped.
        if !procs.is_empty() {
            let live: BTreeMap<u32, &ProcLite> = procs.iter().map(|p| (p.pid, p)).collect();
            for (cg, pids) in &mut self.moved {
                let owner_procs = self
                    .plan
                    .owners
                    .iter()
                    .find(|o| o.cgroup.as_deref() == Some(cg.as_str()))
                    .map(|o| o.processes.as_slice());
                pids.retain(|pid| {
                    live.get(pid).is_some_and(|p| {
                        owner_procs.is_none_or(|pats| any_process_matches(pats, p))
                    })
                });
            }
        }
        let mut joined = 0;
        for (cg, pids) in assign_pids(&self.plan.owners, procs, self.self_pid) {
            for pid in pids {
                if self.moved.get(&cg).is_some_and(|m| m.contains(&pid)) {
                    continue;
                }
                // Write directly instead of pushing per-PID entries into the
                // long-lived journal; revert() drains live `cgroup.procs` so
                // exited/reused PIDs are never ripped out of unrelated cgroups.
                match self
                    .host
                    .write(&procs_file(&cgroup_path(&cg)), &pid.to_string())
                {
                    Ok(()) => {
                        self.moved.entry(cg.clone()).or_default().insert(pid);
                        joined += 1;
                    }
                    Err(err) => tracing::debug!(pid, %err, "independent NIC: process not attached"),
                }
            }
        }
        self.statuses = self.compute_status();
        joined
    }

    fn compute_status(&self) -> Vec<RuleStatus> {
        let mut out = self.plan.statuses.clone();
        for sel in &self.plan.selectors {
            if !matches!(sel.action, SelAction::Mark(_)) {
                continue;
            }
            let attached = match &sel.cgroup {
                Some(cg) => self.moved.get(cg).is_some_and(|m| !m.is_empty()),
                None => true,
            };
            if let Some(s) = out.iter_mut().find(|s| s.rule_id == sel.rule_id) {
                s.state = if attached {
                    PathState::Active
                } else {
                    PathState::Pending
                };
                s.detail = if attached {
                    "marking and routing installed".to_owned()
                } else {
                    "installed; waiting for a matching process".to_owned()
                };
            }
        }
        out
    }
}

impl<H: HostOps> IndependentNicPolicy for LinuxIndependentNic<H> {
    fn plan(&self, rules: &[RoutingRule], adapters: &[NetworkInterfaceInfo]) -> Plan {
        compile_plan(TargetOs::Linux, rules, adapters)
    }

    fn apply(&mut self, plan: &Plan, procs: &[ProcLite]) -> Result<()> {
        self.revert();
        let _ = cleanup_leftovers(&self.host);
        self.statuses = plan.statuses.clone();
        self.plan = Plan::default();
        if plan.is_empty() {
            self.plan = plan.clone();
            return Ok(());
        }
        if let Err(err) = self.install(plan, procs) {
            let mut problems = self.drain_owned_cgroups();
            problems.extend(self.journal.unwind(&self.host));
            self.moved.clear();
            for p in problems {
                tracing::warn!(problem = %p, "independent NIC rollback");
            }
            self.statuses = plan
                .statuses
                .iter()
                .map(|s| RuleStatus {
                    state: PathState::Pending,
                    detail: format!("apply failed: {err}"),
                    ..s.clone()
                })
                .collect();
            return Err(err).context("independent NIC path");
        }
        Ok(())
    }

    fn revert(&mut self) -> Vec<String> {
        let mut problems = self.drain_owned_cgroups();
        problems.extend(self.journal.unwind(&self.host));
        self.moved.clear();
        self.plan = Plan::default();
        self.statuses.clear();
        problems
    }

    fn status(&self) -> Vec<RuleStatus> {
        self.statuses.clone()
    }

    fn refresh(&mut self, procs: &[ProcLite]) -> usize {
        self.refresh_pids(procs)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::independent_nic::fake::{adapter, with_gateway, FakeHost};

    fn rule(id: &str, procs: &[&str], nic: &str) -> RoutingRule {
        RoutingRule {
            id: id.into(),
            processes: procs.iter().map(|s| (*s).into()).collect(),
            action: RuleAction::DirectNic(nic.into()),
            ..RoutingRule::default()
        }
    }

    fn proc(pid: u32, name: &str) -> ProcLite {
        ProcLite {
            pid,
            name: name.into(),
            path: format!("/usr/bin/{name}"),
        }
    }

    fn sample_plan() -> Plan {
        let nics = [with_gateway(adapter("eth1", "10.1.0.5", true), "10.1.0.1")];
        let mut r = rule("web", &["curl"], "eth1");
        r.ports = vec!["443".into(), "8000-8100".into()];
        r.protocol = TransportProtocol::Tcp;
        compile_plan(TargetOs::Linux, &[r], &nics)
    }

    #[test]
    fn nft_script_marks_cgroup_traffic_and_snats() {
        let s = nft_script(&sample_plan());
        assert!(s.starts_with("table inet pf_direct_nic {"));
        assert!(s.contains(
            "socket cgroupv2 level 2 \"proxyfilter-nic/r1-web\" meta nfproto ipv4 tcp dport { 443, 8000-8100 } meta mark set 0x2e1c0001 accept"
        ));
        // eth1 has an IPv6 address, so v6 is marked too.
        assert!(s.contains(
            "meta nfproto ipv6 tcp dport { 443, 8000-8100 } meta mark set 0x2e1c0001 accept"
        ));
        assert!(s.contains("meta nfproto ipv4 meta mark 0x2e1c0001 oifname \"eth1\" masquerade"));
        assert!(s.contains("meta nfproto ipv6 meta mark 0x2e1c0001 oifname \"eth1\" masquerade"));
        assert!(s.contains("type route hook output priority -145; policy accept;"));
        assert!(s.contains("meta mark 0x00001898 return"));
        assert!(s.contains("fib daddr type { local, broadcast, multicast } return"));
    }

    #[test]
    fn family_without_nic_support_is_dropped_not_leaked() {
        let nics = [adapter("eth1", "10.1.0.5", false)];
        let plan = compile_plan(TargetOs::Linux, &[rule("a", &["curl"], "eth1")], &nics);
        let s = nft_script(&plan);
        assert!(s.contains("meta nfproto ipv4 meta mark set 0x2e1c0001 accept"));
        assert!(s.contains("meta nfproto ipv6 drop"));
        assert!(s.contains("meta nfproto ipv4 meta mark 0x2e1c0001 oifname \"eth1\" masquerade"));
        assert!(!s.contains("meta nfproto ipv6 meta mark"));
    }

    #[test]
    fn uid_selector_renders_in_nft_and_iptables() {
        let mut plan = sample_plan();
        plan.selectors[0].cgroup = None;
        plan.selectors[0].uid = Some(1000);
        let nft = nft_script(&plan);
        assert!(nft.contains("meta skuid 1000 meta nfproto ipv4"));
        let ipt = iptables_rules(&plan, &plan.selectors[0], false, &[]);
        assert!(ipt[0]
            .windows(3)
            .any(|w| w == ["-m", "owner", "--uid-owner"]));
        assert!(ipt[0].contains(&"1000".to_owned()));
    }

    #[test]
    fn cidr_and_any_protocol_ports_render() {
        let nics = [adapter("eth1", "10.1.0.5", true)];
        let mut r = rule("a", &[], "eth1");
        r.cidrs = vec!["10.9.0.0/16".into(), "2001:db8::/32".into()];
        r.ports = vec!["53".into()];
        let s = nft_script(&compile_plan(TargetOs::Linux, &[r], &nics));
        assert!(s.contains("meta nfproto ipv4 ip daddr { 10.9.0.0/16 } meta l4proto { tcp, udp } th dport { 53 } meta mark set"));
        assert!(s.contains("meta nfproto ipv6 ip6 daddr { 2001:db8::/32 } meta l4proto"));
        assert!(!s.contains("socket cgroupv2"));
    }

    #[test]
    fn route_steps_pair_exact_undo() {
        let nic = sample_plan().nics[0].clone();
        let steps = nic_route_steps(&nic);
        let text: Vec<(String, String)> = steps
            .iter()
            .map(|r| match (&r.forward, &r.undo) {
                (Step::Cmd { argv: a, .. }, Step::Cmd { argv: b, .. }) => {
                    (a.join(" "), b.join(" "))
                }
                _ => panic!(),
            })
            .collect();
        assert_eq!(
            text[0].0,
            "ip -4 route add default via 10.1.0.1 dev eth1 table 41001"
        );
        assert_eq!(
            text[0].1,
            "ip -4 route del default via 10.1.0.1 dev eth1 table 41001"
        );
        assert_eq!(
            text[1].0,
            "ip -4 rule add pref 18001 fwmark 0x2e1c0001 lookup 41001"
        );
        assert_eq!(
            text[1].1,
            "ip -4 rule del pref 18001 fwmark 0x2e1c0001 lookup 41001"
        );
        // IPv6 symmetrical; no gateway known -> on-link default (point-to-point).
        assert_eq!(text[2].0, "ip -6 route add default dev eth1 table 41001");
        assert_eq!(
            text[3].0,
            "ip -6 rule add pref 18001 fwmark 0x2e1c0001 lookup 41001"
        );
    }

    #[test]
    fn iptables_fallback_has_exact_deletes() {
        let plan = sample_plan();
        let steps = iptables_steps(&plan, false);
        let f: Vec<String> = steps
            .iter()
            .map(|r| match &r.forward {
                Step::Cmd { argv, .. } => argv.join(" "),
                _ => String::new(),
            })
            .collect();
        assert_eq!(f[0], "iptables -t mangle -N PF_NIC_MARK");
        assert!(f.contains(
            &"iptables -t mangle -A PF_NIC_MARK -m mark --mark 0x00001898 -j RETURN".to_owned()
        ));
        assert!(f.contains(
            &"iptables -t mangle -A PF_NIC_MARK -m addrtype --dst-type BROADCAST -j RETURN"
                .to_owned()
        ));
        let rule_idx = f
            .iter()
            .position(|l| {
                l == "iptables -t mangle -A PF_NIC_MARK -m cgroup --path proxyfilter-nic/r1-web -p tcp -m multiport --dports 443,8000:8100 -j MARK --set-mark 0x2e1c0001"
            })
            .expect("mark rule");
        assert!(f.contains(&"iptables -t mangle -I OUTPUT 1 -j PF_NIC_MARK".to_owned()));
        assert!(f.contains(
            &"iptables -t nat -A PF_NIC_SNAT -m mark --mark 0x2e1c0001 -o eth1 -j MASQUERADE"
                .to_owned()
        ));
        let undo = match &steps[rule_idx].undo {
            Step::Cmd { argv, .. } => argv.join(" "),
            _ => String::new(),
        };
        assert!(undo.starts_with("iptables -t mangle -D PF_NIC_MARK -m cgroup"));

        // IPv4-only NIC skips ip6tables nat chain and BROADCAST match while keeping DROP.
        let v4_only = compile_plan(
            TargetOs::Linux,
            &[rule("a", &["curl"], "eth1")],
            &[adapter("eth1", "10.1.0.5", false)],
        );
        let f6: Vec<String> = iptables_steps(&v4_only, true)
            .iter()
            .map(|r| match &r.forward {
                Step::Cmd { argv, .. } => argv.join(" "),
                _ => String::new(),
            })
            .collect();
        assert!(!f6.iter().any(|l| l.contains("BROADCAST")));
        assert!(!f6.iter().any(|l| l.contains(" -t nat ")));
        assert!(f6.iter().any(|l| l.ends_with("-j DROP")));
    }

    #[test]
    fn apply_installs_in_order_and_revert_is_exact_and_idempotent() {
        let host = FakeHost::default();
        host.output(
            "ip -4 rule show",
            "0:\tfrom all lookup local\n32766:\tfrom all lookup main\n",
        );
        let mut p = LinuxIndependentNic::new(host, 4242);
        let plan = sample_plan();
        p.apply(
            &plan,
            &[proc(50, "curl"), proc(51, "bash"), proc(4242, "curl")],
        )
        .unwrap();
        let log = p.host().all();
        let pos = |needle: &str| {
            log.iter()
                .position(|l| l.contains(needle))
                .unwrap_or_else(|| panic!("{needle}"))
        };
        assert!(pos("ip -4 route add default via 10.1.0.1") < pos("nft -f -"));
        assert!(pos("#mkdir /sys/fs/cgroup/proxyfilter-nic/r1-web") < pos("nft -f -"));
        assert!(
            pos("nft -f -") < pos("#write /sys/fs/cgroup/proxyfilter-nic/r1-web/cgroup.procs 50")
        );
        assert_eq!(
            p.host().writes().len(),
            1,
            "own pid and non-matching process stay put"
        );
        assert_eq!(p.status()[0].state, PathState::Active);

        // Simulate kernel state: PID 50 currently resides in the cgroup.
        p.host()
            .file("/sys/fs/cgroup/proxyfilter-nic/r1-web/cgroup.procs", "50\n");
        assert!(p.revert().is_empty());
        let after = p.host().all();
        assert!(after
            .iter()
            .any(|l| l == "nft delete table inet pf_direct_nic"));
        assert!(after
            .iter()
            .any(|l| l == "#write /sys/fs/cgroup/cgroup.procs 50"));
        assert!(after
            .iter()
            .any(|l| l == "ip -4 rule del pref 18001 fwmark 0x2e1c0001 lookup 41001"));
        assert!(after
            .iter()
            .any(|l| l == "#rmdir /sys/fs/cgroup/proxyfilter-nic"));
        let n = after.len();
        assert!(p.revert().is_empty());
        assert_eq!(p.host().all().len(), n, "second revert runs nothing");
    }

    #[test]
    fn failed_apply_rolls_back_and_reports_pending() {
        let host = FakeHost::default();
        host.fail("nft -f -", "Error: socket cgroupv2 unsupported");
        host.fail("iptables --version", "not found");
        let mut p = LinuxIndependentNic::new(host, 1);
        let err = p.apply(&sample_plan(), &[proc(50, "curl")]).unwrap_err();
        assert!(format!("{err:#}").contains("cgroupv2 unsupported"));
        let all = p.host().all();
        assert!(all
            .iter()
            .any(|l| l == "ip -4 route del default via 10.1.0.1 dev eth1 table 41001"));
        assert!(!all.iter().any(|l| l.starts_with("#write")));
        assert_eq!(p.status()[0].state, PathState::Pending);
        assert!(p.status()[0].detail.contains("apply failed"));
    }

    #[test]
    fn nft_failure_with_cgroup_falls_back_to_iptables() {
        let host = FakeHost::default();
        host.fail(
            "nft list table inet pf_direct_nic",
            "No such file or directory",
        );
        host.fail(
            "nft -f -",
            "Error: Could not process rule: No such file or directory",
        );
        let mut p = LinuxIndependentNic::new(host, 1);
        p.apply(&sample_plan(), &[proc(50, "curl")]).unwrap();
        let all = p.host().commands();
        assert!(all.iter().any(|l| l == "nft -f -"));
        assert!(all
            .iter()
            .any(|l| l.starts_with("iptables -t mangle -A PF_NIC_MARK")));
        assert!(!all
            .iter()
            .any(|l| l == "nft delete table inet pf_direct_nic"));
        assert_eq!(p.status()[0].state, PathState::Active);
    }

    #[test]
    fn iptables_is_used_only_when_nft_is_missing() {
        let host = FakeHost::default();
        host.fail("nft --version", "not found");
        let mut p = LinuxIndependentNic::new(host, 1);
        p.apply(&sample_plan(), &[]).unwrap();
        let all = p.host().commands();
        assert!(all
            .iter()
            .any(|l| l.starts_with("iptables -t mangle -A PF_NIC_MARK")));
        assert!(!all.iter().any(|l| l == "nft -f -"));
        assert_eq!(p.status()[0].state, PathState::Pending);
    }

    #[test]
    fn leftover_cleanup_removes_only_tagged_objects() {
        let host = FakeHost::default();
        host.output("ip -4 rule show", "1899:\tnot from all fwmark 0x1898 lookup 1898\n18002:\tfrom all fwmark 0x2e1c0002 lookup 41002\n18003:\tfrom all fwmark 0x1234 lookup 41003\n");
        host.dir("/sys/fs/cgroup/proxyfilter-nic");
        host.dir("/sys/fs/cgroup/proxyfilter-nic/r1-web");
        host.file("/sys/fs/cgroup/proxyfilter-nic/r1-web/cgroup.procs", "77\n");
        let notes = cleanup_leftovers(&host);
        let cmds = host.commands();
        assert!(cmds.contains(&"nft delete table inet pf_direct_nic".to_owned()));
        assert!(
            cmds.contains(&"ip -4 rule del pref 18002 fwmark 0x2e1c0002 lookup 41002".to_owned())
        );
        assert!(cmds.contains(&"ip -4 route flush table 41002".to_owned()));
        assert!(!cmds
            .iter()
            .any(|c| c.contains("1898") || c.contains("18003")));
        assert!(!cmds
            .iter()
            .any(|c| c.contains("flush ruleset") || c.contains("rule flush")));
        assert!(host
            .writes()
            .contains(&("/sys/fs/cgroup/cgroup.procs".into(), "77".into())));
        assert!(notes.len() >= 3);
    }

    #[test]
    fn refresh_attaches_only_new_processes_and_prunes_exited() {
        let host = FakeHost::default();
        let mut p = LinuxIndependentNic::new(host, 1);
        p.apply(&sample_plan(), &[]).unwrap();
        assert_eq!(p.status()[0].state, PathState::Pending);
        assert_eq!(p.refresh_pids(&[proc(60, "curl")]), 1);
        assert_eq!(p.refresh_pids(&[proc(60, "curl"), proc(61, "curl")]), 1);
        assert_eq!(p.status()[0].state, PathState::Active);
        // Once matching processes exit (or PID is reused by another binary), flip back to Pending.
        assert_eq!(p.refresh_pids(&[proc(60, "bash")]), 0);
        assert_eq!(p.status()[0].state, PathState::Pending);
    }

    #[test]
    fn empty_plan_installs_nothing() {
        let host = FakeHost::default();
        let mut p = LinuxIndependentNic::new(host, 1);
        p.apply(&Plan::default(), &[]).unwrap();
        assert!(!p
            .host()
            .commands()
            .iter()
            .any(|c| c.contains("add") || c.contains("-f -")));
    }

    #[test]
    fn iptables_fallback_refuses_missing_ip6tables_when_plan_needs_ipv6() {
        let host = FakeHost::default();
        host.fail("nft --version", "not found");
        host.fail("ip6tables --version", "not found");
        let mut p = LinuxIndependentNic::new(host, 1);
        assert!(p.apply(&sample_plan(), &[]).is_err());
    }

    #[test]
    fn revert_does_not_touch_exited_or_reused_pids() {
        let host = FakeHost::default();
        let mut p = LinuxIndependentNic::new(host, 1);
        p.apply(&sample_plan(), &[]).unwrap();
        assert_eq!(p.refresh_pids(&[proc(60, "curl")]), 1);
        // Process 60 exited and is no longer listed in the cgroup; a live child 77 is.
        let cg = p.plan.selectors[0].cgroup.as_ref().unwrap().clone();
        p.host().file(&procs_file(&cgroup_path(&cg)), "77\n");
        let before = p.host().writes().len();
        p.revert();
        let after = &p.host().writes()[before..];
        assert!(after
            .iter()
            .any(|(path, val)| path == "/sys/fs/cgroup/cgroup.procs" && val == "77"));
        assert!(!after
            .iter()
            .any(|(path, val)| path == "/sys/fs/cgroup/cgroup.procs" && val == "60"));
    }
}
