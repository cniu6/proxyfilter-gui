//! Windows backend: reports `Unsupported`, installs nothing.
//!
//! Evaluated variant: a WinDivert network-layer filter on the owning PID
//! (flow-established layer gives PID), then re-injecting each outbound packet
//! with `Network.IfIdx` of the chosen NIC after rewriting the source address.
//! Sending with another `IfIdx` does skip route selection, but the connection
//! keeps the first NIC's source address, so a sound version also needs a
//! stateful NAT for replies (rewrite inbound destination back, fix checksums,
//! TCP/UDP/ICMP state, fragmentation, MTU differences) living in a loaded
//! kernel driver. Likewise, WFP ALE/connect-redirect cannot rewrite egress
//! interface without a callout/NAT driver, and `IP_UNICAST_IF` covers only
//! sockets owned by this process. That is a second data plane that cannot be
//! verified without a dual-NIC machine, and loading drivers is outside this
//! feature. So the only honest Windows behaviour is: report `Unsupported` and
//! leave the relay path (which binds sockets with `IP_UNICAST_IF`) untouched.

use super::*;

pub const LIMITATION: &str = "Windows has no driverless per-process NIC policy; the independent path would need a WinDivert NAT with source rewrite, so the relay path keeps serving this rule";

#[derive(Default)]
pub struct WindowsIndependentNic {
    statuses: Vec<RuleStatus>,
}

impl IndependentNicPolicy for WindowsIndependentNic {
    fn plan(&self, rules: &[RoutingRule], adapters: &[NetworkInterfaceInfo]) -> Plan {
        compile_plan(TargetOs::Windows, rules, adapters)
    }

    fn apply(&mut self, plan: &Plan, _procs: &[ProcLite]) -> anyhow::Result<()> {
        self.statuses = plan.statuses.clone();
        Ok(())
    }

    fn revert(&mut self) -> Vec<String> {
        self.statuses.clear();
        Vec::new()
    }

    fn status(&self) -> Vec<RuleStatus> {
        self.statuses.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn per_app_rules_are_reported_unsupported_and_nothing_is_installed() {
        let rule = RoutingRule {
            id: "a".into(),
            processes: vec!["curl.exe".into()],
            action: RuleAction::DirectNic("Ethernet 2".into()),
            ..RoutingRule::default()
        };
        let mut p = WindowsIndependentNic::default();
        let plan = p.plan(&[rule], &[]);
        assert!(plan.is_empty());
        p.apply(&plan, &[]).unwrap();
        assert_eq!(p.status()[0].state, PathState::Unsupported);
        assert!(p.status()[0].detail.contains("relay path"));
        assert!(p.revert().is_empty() && p.status().is_empty());
    }
}
