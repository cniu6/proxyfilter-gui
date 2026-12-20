//! macOS backend: a pf anchor with `route-to` for destination/port/protocol
//! rules. pf cannot match a process or a binary path, so per-binary rules are
//! `Unsupported` (see `compile_plan`), never silently ignored.
//!
//! Source rewriting: packets keep the default NIC's source address, so the
//! anchor also holds a `nat` rule per NIC. Not verified on a dual-NIC Mac.

use super::*;
use crate::redirect::pf::rules::{hooks_present, parse_token, PFCTL};
use anyhow::{bail, Context, Result};

/// Inside the stock `com.apple/*` hook, separate from the redirect engine's anchor.
pub const ANCHOR: &str = PF_ANCHOR;

// macOS `pfctl` rejects `self` inside `table` definitions; exclude `self` in rules.
const SKIP4: &str = "0.0.0.0/8, 127.0.0.0/8, 169.254.0.0/16, 224.0.0.0/4, 255.255.255.255";
const SKIP6: &str = "::, ::1, fe80::/10, ff00::/8";

fn pf_ports(ports: &[(u16, u16)]) -> String {
    let list = ports
        .iter()
        .map(|(a, b)| {
            if a == b {
                a.to_string()
            } else {
                format!("{a}:{b}")
            }
        })
        .collect::<Vec<_>>()
        .join(", ");
    format!("port {{ {list} }}")
}

/// `proto`/`port` clause shared by the filter and nat lines.
fn l4_clause(sel: &Selector) -> (String, String) {
    let proto = match (sel.protocol, sel.ports.is_empty()) {
        (TransportProtocol::Tcp, _) => "proto tcp ",
        (TransportProtocol::Udp, _) => "proto udp ",
        (_, true) => "",
        _ => "proto { tcp, udp } ",
    };
    let port = if sel.ports.is_empty() {
        String::new()
    } else {
        format!(" {}", pf_ports(&sel.ports))
    };
    (proto.to_owned(), port)
}

fn dest(nets: &[IpNet], v6: bool) -> String {
    if nets.is_empty() {
        if v6 {
            "! <pf_nic_skip6>".to_owned()
        } else {
            "! <pf_nic_skip4>".to_owned()
        }
    } else {
        format!(
            "{{ {} }}",
            nets.iter()
                .map(|n| n.to_string())
                .collect::<Vec<_>>()
                .join(", ")
        )
    }
}

fn selector_families(sel: &Selector) -> Vec<(bool, &[IpNet])> {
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

/// The anchor's whole ruleset, tables and translation lines first as pf requires.
pub fn pf_script(plan: &Plan) -> String {
    let mut need_skip4 = false;
    let mut need_skip6 = false;
    let mut nat = String::new();
    let mut filter = String::new();
    for sel in &plan.selectors {
        let (proto, port) = l4_clause(sel);
        let user_clause = sel
            .uid
            .map(|uid| format!(" user {uid}"))
            .unwrap_or_default();
        for (v6, nets) in selector_families(sel) {
            if nets.is_empty() {
                if v6 {
                    need_skip6 = true;
                } else {
                    need_skip4 = true;
                }
            }
            let inet = if v6 { "inet6" } else { "inet" };
            let to = dest(nets, v6);
            let nic = match sel.action {
                SelAction::Mark(k) => Some(&plan.nics[k]),
                SelAction::Drop => None,
            };
            match nic.filter(|n| if v6 { n.has6 } else { n.has4 }) {
                Some(n) => {
                    let gw = if v6 {
                        n.gw6.map(|g| g.to_string())
                    } else {
                        n.gw4.map(|g| g.to_string())
                    };
                    let hop = match gw {
                        Some(g) => format!("({} {g})", n.if_name),
                        None => n.if_name.clone(),
                    };
                    // `user` is valid only on pf filter lines, never on `nat`.
                    nat.push_str(&format!(
                        "nat on {if_} {inet} {proto}from ! ({if_}) to {to}{port} -> ({if_})\n",
                        if_ = n.if_name
                    ));
                    filter.push_str(&format!(
                        "pass out quick on ! {} route-to {hop} {inet} {proto}from any to {to}{port}{user_clause} keep state\n",
                        n.if_name
                    ));
                }
                None => filter.push_str(&format!(
                    "block drop out quick {inet} {proto}from any to {to}{port}{user_clause}\n"
                )),
            }
        }
    }
    let mut tables = String::new();
    let mut self_bypass = String::new();
    if need_skip4 {
        tables.push_str(&format!("table <pf_nic_skip4> const {{ {SKIP4} }}\n"));
        self_bypass.push_str("pass out quick inet from any to self keep state\n");
    }
    if need_skip6 {
        tables.push_str(&format!("table <pf_nic_skip6> const {{ {SKIP6} }}\n"));
        self_bypass.push_str("pass out quick inet6 from any to self keep state\n");
    }
    tables + &nat + &self_bypass + &filter
}

pub struct MacOsIndependentNic<H: HostOps> {
    host: H,
    journal: Journal,
    statuses: Vec<RuleStatus>,
}

impl<H: HostOps> MacOsIndependentNic<H> {
    pub fn new(host: H) -> Self {
        Self {
            host,
            journal: Journal::default(),
            statuses: Vec::new(),
        }
    }

    pub fn host(&self) -> &H {
        &self.host
    }

    fn pfctl(&self, args: &[&str]) -> Result<CmdOutput> {
        let mut argv = vec![PFCTL.to_owned()];
        argv.extend(args.iter().map(|s| (*s).to_owned()));
        let out = self.host.run(&argv, None)?;
        if !out.ok() {
            bail!("{} failed: {}", argv.join(" "), out.stderr.trim());
        }
        Ok(out)
    }

    /// Our anchor is tagged, so flushing it can never touch foreign rules.
    pub fn cleanup_leftovers(&self) {
        let has_rules = self
            .host
            .run(
                &[
                    PFCTL.into(),
                    "-a".into(),
                    ANCHOR.into(),
                    "-s".into(),
                    "rules".into(),
                ],
                None,
            )
            .is_ok_and(|o| o.ok() && !o.stdout.trim().is_empty());
        if has_rules {
            let _ = self.pfctl(&["-a", ANCHOR, "-F", "all"]);
        }
    }

    fn install(&mut self, plan: &Plan) -> Result<()> {
        let nat = self.pfctl(&["-s", "nat"])?;
        let filter = self.pfctl(&["-s", "rules"])?;
        let has_nat_anchor = nat.stdout.contains("nat-anchor \"com.apple/*\"");
        if !has_nat_anchor || !hooks_present(&nat.stdout, &filter.stdout) {
            bail!(
                "pf main ruleset has no com.apple nat/filter anchors; restore /etc/pf.conf first"
            );
        }
        let anchor = Step::cmd_stdin(&[PFCTL, "-a", ANCHOR, "-f", "-"], pf_script(plan));
        self.journal.exec(
            &self.host,
            Reversible {
                forward: anchor,
                undo: Step::cmd(&[PFCTL, "-a", ANCHOR, "-F", "all"]),
            },
        )?;
        let enabled = self.pfctl(&["-E"])?;
        let Some(token) = parse_token(&format!("{}{}", enabled.stdout, enabled.stderr)) else {
            bail!("pfctl -E succeeded but gave no enable token; a pf enable reference may remain");
        };
        self.journal.record(Step::cmd(&[PFCTL, "-X", &token]));
        Ok(())
    }
}

impl<H: HostOps> IndependentNicPolicy for MacOsIndependentNic<H> {
    fn plan(&self, rules: &[RoutingRule], adapters: &[NetworkInterfaceInfo]) -> Plan {
        compile_plan(TargetOs::MacOs, rules, adapters)
    }

    fn apply(&mut self, plan: &Plan, _procs: &[ProcLite]) -> Result<()> {
        self.revert();
        self.cleanup_leftovers();
        self.statuses = plan.statuses.clone();
        if plan.is_empty() {
            return Ok(());
        }
        if let Err(err) = self.install(plan) {
            for p in self.journal.unwind(&self.host) {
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
        for s in &mut self.statuses {
            if plan
                .selectors
                .iter()
                .any(|x| x.rule_id == s.rule_id && matches!(x.action, SelAction::Mark(_)))
            {
                s.state = PathState::Active;
                s.detail = "pf route-to installed".to_owned();
            }
        }
        Ok(())
    }

    fn revert(&mut self) -> Vec<String> {
        self.statuses.clear();
        self.journal.unwind(&self.host)
    }

    fn status(&self) -> Vec<RuleStatus> {
        self.statuses.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::independent_nic::fake::{adapter, with_gateway, FakeHost};

    fn plan_for(mut r: RoutingRule, a: NetworkInterfaceInfo) -> Plan {
        r.action = RuleAction::DirectNic(a.name.clone());
        compile_plan(TargetOs::MacOs, &[r], &[a])
    }

    #[test]
    fn script_routes_by_destination_with_nat_and_loop_guard() {
        let mut r = RoutingRule {
            id: "a".into(),
            ..RoutingRule::default()
        };
        r.cidrs = vec!["10.9.0.0/16".into()];
        r.ports = vec!["443".into(), "8000-8100".into()];
        r.protocol = TransportProtocol::Tcp;
        let p = plan_for(
            r,
            with_gateway(adapter("en1", "192.168.5.9", false), "192.168.5.1"),
        );
        let s = pf_script(&p);
        assert_eq!(
            s,
            "nat on en1 inet proto tcp from ! (en1) to { 10.9.0.0/16 } port { 443, 8000:8100 } -> (en1)\n\
             pass out quick on ! en1 route-to (en1 192.168.5.1) inet proto tcp from any to { 10.9.0.0/16 } port { 443, 8000:8100 } keep state\n"
        );
    }

    #[test]
    fn point_to_point_uses_bare_interface_and_missing_family_blocks() {
        let mut r = RoutingRule {
            id: "a".into(),
            ..RoutingRule::default()
        };
        r.ports = vec!["53".into()];
        let p = plan_for(r, adapter("utun5", "10.8.0.2", false));
        let s = pf_script(&p);
        assert!(s.contains("table <pf_nic_skip4> const { 0.0.0.0/8, 127.0.0.0/8,"));
        assert!(s.contains("table <pf_nic_skip6> const { ::, ::1,"));
        assert!(!s.contains("const { self"));
        assert!(s.contains("pass out quick inet from any to self keep state"));
        assert!(s.contains("pass out quick inet6 from any to self keep state"));
        assert!(s.contains(
            "route-to utun5 inet proto { tcp, udp } from any to ! <pf_nic_skip4> port { 53 } keep state"
        ));
        assert!(s.contains(
            "block drop out quick inet6 proto { tcp, udp } from any to ! <pf_nic_skip6> port { 53 }"
        ));
    }

    #[test]
    fn uid_selector_applies_to_filter_only_not_nat() {
        let mut r = RoutingRule {
            id: "a".into(),
            ..RoutingRule::default()
        };
        r.ports = vec!["443".into()];
        let mut p = plan_for(r, adapter("en1", "192.168.5.9", false));
        p.selectors[0].uid = Some(501);
        let s = pf_script(&p);
        let nat_line = s.lines().find(|l| l.starts_with("nat ")).unwrap();
        let pass_line = s
            .lines()
            .find(|l| l.starts_with("pass ") && !l.contains("to self"))
            .unwrap();
        let block_line = s.lines().find(|l| l.starts_with("block ")).unwrap();
        assert!(!nat_line.contains("user "));
        assert!(pass_line.contains("user 501 keep state"));
        assert!(block_line.ends_with("user 501"));
    }

    #[test]
    fn per_binary_rules_are_unsupported_in_plan_and_status() {
        let r = RoutingRule {
            id: "app".into(),
            processes: vec!["Safari".into()],
            action: RuleAction::DirectNic("en1".into()),
            ..RoutingRule::default()
        };
        let mut m = MacOsIndependentNic::new(FakeHost::default());
        let plan = m.plan(&[r], &[adapter("en1", "1.1.1.1", false)]);
        m.apply(&plan, &[]).unwrap();
        assert_eq!(m.status()[0].state, PathState::Unsupported);
        assert!(m.host().commands().iter().all(|c| !c.contains("-f -")));
    }

    fn pf_host() -> FakeHost {
        let host = FakeHost::default();
        host.output(
            "/sbin/pfctl -s nat",
            "nat-anchor \"com.apple/*\" all\nrdr-anchor \"com.apple/*\" all\n",
        );
        host.output("/sbin/pfctl -s rules", "anchor \"com.apple/*\" all\n");
        host.output("/sbin/pfctl -E", "Token : 777\n");
        host
    }

    #[test]
    fn apply_loads_anchor_and_revert_releases_exactly_our_token() {
        let mut r = RoutingRule {
            id: "a".into(),
            ..RoutingRule::default()
        };
        r.ports = vec!["53".into()];
        let plan = plan_for(r, adapter("en1", "1.1.1.1", false));
        let mut m = MacOsIndependentNic::new(pf_host());
        m.apply(&plan, &[]).unwrap();
        assert_eq!(m.status()[0].state, PathState::Active);
        assert!(m.revert().is_empty());
        let c = m.host().commands();
        assert!(c.contains(&"/sbin/pfctl -X 777".to_owned()));
        assert!(c
            .iter()
            .any(|l| l == "/sbin/pfctl -a com.apple/proxyfilter-nic -F all"));
        let n = c.len();
        m.revert();
        assert_eq!(m.host().commands().len(), n);
    }

    #[test]
    fn missing_system_hooks_abort_without_loading_rules() {
        let mut r = RoutingRule {
            id: "a".into(),
            ..RoutingRule::default()
        };
        r.ports = vec!["53".into()];
        let plan = plan_for(r, adapter("en1", "1.1.1.1", false));
        let host = FakeHost::default();
        let mut m = MacOsIndependentNic::new(host);
        assert!(m.apply(&plan, &[]).is_err());
        assert!(m.host().commands().iter().all(|c| !c.ends_with("-f -")));
        assert_eq!(m.status()[0].state, PathState::Pending);
    }
}
