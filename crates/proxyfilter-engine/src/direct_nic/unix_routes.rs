//! Temporary kernel routes for CIDR-based `DirectNic` rules on Linux (`ip
//! route`) and macOS (`route`). Mirrors the Windows `CreateIpForwardEntry2`
//! table: every route this engine adds is remembered with its exact delete
//! command and removed on reload, stop or drop. A prefix that already has a
//! route is left alone and never deleted, because it is not ours.
//!
//! The command plans are pure functions so they are unit tested on every
//! platform; only `RouteTable` runs them. Real dual-NIC egress still needs a
//! field check on each OS.

use super::DirectNicRouteSpec;
use ipnet::IpNet;
use std::net::IpAddr;

/// Add and matching delete command for one route, as argv (program first).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RoutePlan {
    pub add: Vec<String>,
    pub delete: Vec<String>,
}

fn family_flag(prefix: &IpNet) -> &'static str {
    match prefix {
        IpNet::V4(_) => "-4",
        IpNet::V6(_) => "-6",
    }
}

/// Only a gateway of the prefix's own family can be the next hop.
fn same_family(prefix: &IpNet, gateway: Option<&str>) -> Option<String> {
    let gw = gateway?.trim();
    // A macOS link-local IPv6 gateway carries its scope (`fe80::1%en0`).
    let bare = gw.split('%').next().unwrap_or(gw);
    let ok = matches!(
        (prefix, bare.parse::<IpAddr>().ok()?),
        (IpNet::V4(_), IpAddr::V4(_)) | (IpNet::V6(_), IpAddr::V6(_))
    );
    ok.then(|| gw.to_owned())
}

/// Route protocol number that marks a route as ours. No routing daemon uses
/// it, so a later start can remove what a killed run left without a list.
pub(crate) const LINUX_ROUTE_PROTO: &str = "152";

/// `ip -4 route add 10.20.0.0/16 via 192.168.42.1 dev wlan1 proto 152 metric 1`
/// and the identical `del`, so only this exact entry is removed later.
pub(crate) fn linux_plan(prefix: &IpNet, if_name: &str, gateway: Option<&str>) -> RoutePlan {
    let mut tail = vec![prefix.trunc().to_string()];
    if let Some(gw) = same_family(prefix, gateway) {
        tail.extend(["via".into(), gw]);
    }
    tail.extend([
        "dev".into(),
        if_name.into(),
        "proto".into(),
        LINUX_ROUTE_PROTO.into(),
        "metric".into(),
        "1".into(),
    ]);
    let build = |verb: &str| {
        let mut argv = vec![
            "ip".to_owned(),
            family_flag(prefix).into(),
            "route".into(),
            verb.into(),
        ];
        argv.extend(tail.iter().cloned());
        argv
    };
    RoutePlan {
        add: build("add"),
        delete: build("del"),
    }
}

/// `route -n add -inet -net 10.20.0.0/16 192.168.42.1`, or `-interface en1`
/// when the NIC has no gateway of that family (point-to-point links).
pub(crate) fn macos_plan(prefix: &IpNet, if_name: &str, gateway: Option<&str>) -> RoutePlan {
    let family = match prefix {
        IpNet::V4(_) => "-inet",
        IpNet::V6(_) => "-inet6",
    };
    let target = match same_family(prefix, gateway) {
        Some(gw) => vec![gw],
        None => vec!["-interface".into(), if_name.into()],
    };
    let build = |verb: &str| {
        let mut argv = vec![
            "route".to_owned(),
            "-n".into(),
            verb.into(),
            family.into(),
            "-net".into(),
            prefix.trunc().to_string(),
        ];
        argv.extend(target.iter().cloned());
        argv
    };
    RoutePlan {
        add: build("add"),
        delete: build("delete"),
    }
}

/// `default via 192.168.42.1 proto dhcp metric 600` → `192.168.42.1`.
pub(crate) fn parse_linux_default_gateway(text: &str) -> Option<String> {
    text.lines().find_map(|line| {
        let mut words = line.split_whitespace();
        while let Some(word) = words.next() {
            if word == "via" {
                return words.next().map(str::to_owned);
            }
        }
        None
    })
}

/// `gateway: 192.168.42.1` line of `route -n get -ifscope en1 default`.
pub(crate) fn parse_macos_gateway(text: &str) -> Option<String> {
    text.lines().find_map(|line| {
        let value = line.trim().strip_prefix("gateway:")?.trim();
        (!value.is_empty()).then(|| value.to_owned())
    })
}

mod runtime {
    use super::*;
    use crate::unix_command::system_tool;

    fn run(argv: &[String]) -> std::io::Result<std::process::Output> {
        system_tool(&argv[0], &argv[1..], &[])
    }

    /// The NIC's own default gateway for one address family, if it has one.
    fn gateway_of(if_name: &str, v6: bool) -> Option<String> {
        if cfg!(target_os = "linux") {
            let family = if v6 { "-6" } else { "-4" };
            let out = system_tool(
                "ip",
                [family, "route", "show", "default", "dev", if_name],
                &[],
            )
            .ok()?;
            out.status
                .success()
                .then(|| parse_linux_default_gateway(&String::from_utf8_lossy(&out.stdout)))
                .flatten()
        } else {
            let mut args = vec!["-n", "get"];
            if v6 {
                args.push("-inet6");
            }
            args.extend(["-ifscope", if_name, "default"]);
            let out = system_tool("route", args, &[]).ok()?;
            out.status
                .success()
                .then(|| parse_macos_gateway(&String::from_utf8_lossy(&out.stdout)))
                .flatten()
        }
    }

    /// Name of the saved route list a killed run leaves for the next start.
    const SAVED: &str = "directnic-routes";

    fn plan_for(prefix: &IpNet, if_name: &str, gateway: Option<&str>) -> RoutePlan {
        if cfg!(target_os = "linux") {
            linux_plan(prefix, if_name, gateway)
        } else {
            macos_plan(prefix, if_name, gateway)
        }
    }

    /// Interface names as the kernel allows them; nothing else reaches argv.
    fn plain_if_name(name: &str) -> bool {
        (1..=15).contains(&name.len())
            && !name.starts_with('-')
            && name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
    }

    fn valid_gateway(text: &str) -> bool {
        if let Some((ip, zone)) = text.split_once('%') {
            ip.parse::<std::net::Ipv6Addr>().is_ok() && plain_if_name(zone)
        } else {
            text.parse::<IpAddr>().is_ok()
        }
    }

    fn route_missing(stderr: &[u8]) -> bool {
        let lower = String::from_utf8_lossy(stderr).to_ascii_lowercase();
        lower.contains("no such process")
            || lower.contains("not in table")
            || lower.contains("not found")
            || lower.contains("no such file")
    }

    /// Delete the routes a previous run saved and never removed. Entries whose
    /// deletion failed for reasons other than absence are kept for retry.
    pub(crate) fn undo_saved() -> bool {
        let saved = crate::leftovers::routes::load(SAVED);
        if saved.is_empty() {
            return false;
        }
        let mut removed = false;
        let mut remaining = Vec::new();
        for entry in saved {
            if !plain_if_name(&entry.nic) {
                continue;
            }
            if entry.gateway.as_deref().is_some_and(|g| !valid_gateway(g)) {
                tracing::warn!(
                    prefix = %entry.prefix,
                    "DirectNIC leftover route skipped due to invalid gateway"
                );
                continue;
            }
            let plan = plan_for(&entry.prefix, &entry.nic, entry.gateway.as_deref());
            match run(&plan.delete) {
                Ok(out) if out.status.success() => removed = true,
                Ok(out) if route_missing(&out.stderr) => {}
                Ok(out) => {
                    tracing::warn!(
                        prefix = %entry.prefix,
                        stderr = %String::from_utf8_lossy(&out.stderr).trim(),
                        "DirectNIC leftover route kept for retry"
                    );
                    remaining.push(entry);
                }
                Err(err) => {
                    tracing::warn!(prefix = %entry.prefix, %err, "DirectNIC leftover route kept for retry");
                    remaining.push(entry);
                }
            }
        }
        crate::leftovers::routes::record(SAVED, &remaining);
        removed
    }

    /// Linux: remove every route carrying our protocol number.
    #[cfg(target_os = "linux")]
    pub(crate) fn flush_marked() -> bool {
        let mut removed = false;
        for family in ["-4", "-6"] {
            let shown = system_tool(
                "ip",
                [
                    "-N",
                    family,
                    "route",
                    "show",
                    "table",
                    "all",
                    "proto",
                    LINUX_ROUTE_PROTO,
                ],
                &[],
            );
            let any =
                shown.is_ok_and(|out| out.status.success() && !out.stdout.trim_ascii().is_empty());
            if any {
                match system_tool(
                    "ip",
                    [
                        family,
                        "route",
                        "flush",
                        "table",
                        "all",
                        "proto",
                        LINUX_ROUTE_PROTO,
                    ],
                    &[],
                ) {
                    Ok(out) if out.status.success() => removed = true,
                    Ok(out) => tracing::warn!(
                        family,
                        stderr = %String::from_utf8_lossy(&out.stderr).trim(),
                        "failed to flush marked DirectNIC routes"
                    ),
                    Err(err) => tracing::warn!(
                        family,
                        %err,
                        "failed to flush marked DirectNIC routes"
                    ),
                }
            }
        }
        removed
    }

    pub(in crate::direct_nic) struct RouteTable {
        /// Delete commands for routes this engine added, oldest first.
        installed: Vec<Vec<String>>,
        /// The same routes as data, saved for the next start.
        saved: Vec<crate::leftovers::RouteEntry>,
    }

    impl RouteTable {
        pub fn new() -> Self {
            Self {
                installed: Vec::new(),
                saved: Vec::new(),
            }
        }

        pub fn clear(&mut self) {
            self.saved.clear();
            for delete in self.installed.drain(..).rev() {
                match run(&delete) {
                    Ok(out) if out.status.success() => {}
                    Ok(out) => tracing::warn!(
                        command = ?delete,
                        stderr = %String::from_utf8_lossy(&out.stderr).trim(),
                        "DirectNIC route cleanup failed"
                    ),
                    Err(err) => {
                        tracing::warn!(command = ?delete, %err, "DirectNIC route cleanup failed")
                    }
                }
            }
            crate::leftovers::routes::record(SAVED, &[]);
        }

        pub fn apply(&mut self, specs: &[DirectNicRouteSpec]) -> anyhow::Result<usize> {
            self.clear();
            for spec in specs {
                if !plain_if_name(&spec.nic_id) {
                    tracing::warn!(
                        rule = %spec.rule_id,
                        nic = %spec.nic_id,
                        "DirectNIC route skipped due to unsafe interface name"
                    );
                    continue;
                }
                let v6 = matches!(spec.prefix, IpNet::V6(_));
                let gateway = spec
                    .gateway
                    .map(|g| g.to_string())
                    .or_else(|| gateway_of(&spec.nic_id, v6));
                let plan = plan_for(&spec.prefix, &spec.nic_id, gateway.as_deref());
                match run(&plan.add) {
                    Ok(out) if out.status.success() => {
                        self.installed.push(plan.delete);
                        self.saved.push(crate::leftovers::RouteEntry {
                            prefix: spec.prefix,
                            nic: spec.nic_id.clone(),
                            gateway: gateway.filter(|g| valid_gateway(g)),
                        });
                        crate::leftovers::routes::record(SAVED, &self.saved);
                    }
                    // Usually "File exists": someone else owns this prefix, so
                    // it is neither replaced nor deleted later.
                    Ok(out) => tracing::warn!(
                        rule = %spec.rule_id,
                        prefix = %spec.prefix,
                        stderr = %String::from_utf8_lossy(&out.stderr).trim(),
                        "DirectNIC route was not added"
                    ),
                    Err(err) => tracing::warn!(
                        rule = %spec.rule_id,
                        prefix = %spec.prefix,
                        %err,
                        "DirectNIC route tool failed"
                    ),
                }
            }
            Ok(self.installed.len())
        }
    }

    impl Drop for RouteTable {
        fn drop(&mut self) {
            self.clear();
        }
    }
}

#[cfg(target_os = "linux")]
pub(crate) use runtime::flush_marked;
pub(crate) use runtime::undo_saved;
pub(super) use runtime::RouteTable;

#[cfg(test)]
mod tests {
    use super::*;

    fn net(s: &str) -> IpNet {
        s.parse().unwrap()
    }

    #[test]
    fn linux_plan_pins_prefix_to_nic_and_deletes_only_that_entry() {
        let plan = linux_plan(&net("10.20.3.4/16"), "wlan1", Some("192.168.42.1"));
        assert_eq!(
            plan.add.join(" "),
            "ip -4 route add 10.20.0.0/16 via 192.168.42.1 dev wlan1 proto 152 metric 1"
        );
        assert_eq!(
            plan.delete.join(" "),
            "ip -4 route del 10.20.0.0/16 via 192.168.42.1 dev wlan1 proto 152 metric 1"
        );
    }

    #[test]
    fn linux_plan_ignores_gateway_of_other_family() {
        let plan = linux_plan(&net("2001:db8::/32"), "eth1", Some("192.168.1.1"));
        assert_eq!(
            plan.add.join(" "),
            "ip -6 route add 2001:db8::/32 dev eth1 proto 152 metric 1"
        );
    }

    #[test]
    fn macos_plan_uses_gateway_or_falls_back_to_interface() {
        let with_gw = macos_plan(&net("10.20.0.0/16"), "en1", Some("192.168.42.1"));
        assert_eq!(
            with_gw.add.join(" "),
            "route -n add -inet -net 10.20.0.0/16 192.168.42.1"
        );
        assert_eq!(
            with_gw.delete.join(" "),
            "route -n delete -inet -net 10.20.0.0/16 192.168.42.1"
        );
        let p2p = macos_plan(&net("2001:db8::/32"), "utun5", None);
        assert_eq!(
            p2p.add.join(" "),
            "route -n add -inet6 -net 2001:db8::/32 -interface utun5"
        );
        let scoped = macos_plan(&net("2001:db8::/32"), "en0", Some("fe80::1%en0"));
        assert_eq!(
            scoped.add.join(" "),
            "route -n add -inet6 -net 2001:db8::/32 fe80::1%en0"
        );
    }

    #[test]
    fn gateway_parsers_read_tool_output() {
        assert_eq!(
            parse_linux_default_gateway(
                "default via 192.168.42.1 proto dhcp src 192.168.42.10 metric 600\n"
            ),
            Some("192.168.42.1".into())
        );
        assert_eq!(
            parse_linux_default_gateway("default dev ppp0 scope link\n"),
            None
        );
        assert_eq!(
            parse_macos_gateway(
                "   route to: default\n    gateway: 192.168.42.1\n  interface: en1\n"
            ),
            Some("192.168.42.1".into())
        );
    }
}
