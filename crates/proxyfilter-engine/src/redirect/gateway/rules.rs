//! The nftables table and policy route of the gateway mode.
//!
//! Only packets arriving from another device on a private address, for an
//! address that is not this machine's, are diverted to our loopback sockets.

use crate::redirect::cmd;
use crate::redirect::nft::ruleset::{self, Entries, Installed};
use anyhow::Result;

/// Name of the gateway's nftables table (family `inet`).
pub(crate) const TABLE: &str = "proxyfilter_gw";
/// Mark that delivers a diverted packet to this machine.
const MARK: u32 = 0x1896;
pub(crate) const ENTRIES: Entries = Entries {
    table: TABLE,
    route_table: 1896,
    pref: 1896,
    mark: MARK,
};

/// Ports of the loopback sockets; `v6` is `(tcp, udp)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Ports {
    pub tcp4: u16,
    pub udp4: u16,
    pub v6: Option<(u16, u16)>,
}

/// Never diverted: this host, link-local (cloud metadata included), multicast
/// and broadcast. A device must not reach this machine's loopback through us.
const SKIP4: &str = "0.0.0.0/8, 127.0.0.0/8, 169.254.0.0/16, 224.0.0.0/4, 255.255.255.255";
const SKIP6: &str = "::, ::1, fe80::/10, ff00::/8";
/// Only these sources are served, so a machine with a public interface is not
/// an open relay for the Internet.
const LAN4: &str = "10.0.0.0/8, 100.64.0.0/10, 169.254.0.0/16, 172.16.0.0/12, 192.168.0.0/16";
const LAN6: &str = "fc00::/7, fe80::/10";

/// The whole table as one atomic `nft -f` script.
pub(crate) fn script(ports: Ports) -> String {
    let divert = |family: &str, to: &str, address: &str, proto: &str, port: u16| {
        format!(
            "    meta nfproto {family} meta l4proto {proto} tproxy {to} to {address}:{port} \
             meta mark set {MARK:#x} accept\n"
        )
    };
    let mut diverts = divert("ipv4", "ip", "127.0.0.1", "tcp", ports.tcp4)
        + &divert("ipv4", "ip", "127.0.0.1", "udp", ports.udp4);
    if let Some((tcp, udp)) = ports.v6 {
        diverts += &divert("ipv6", "ip6", "[::1]", "tcp", tcp);
        diverts += &divert("ipv6", "ip6", "[::1]", "udp", udp);
    }
    format!(
        "create table inet {TABLE}\n\
         table inet {TABLE} {{\n  \
         chain prerouting {{\n    type filter hook prerouting priority -150; policy accept;\n    \
         iifname \"lo\" return\n    \
         meta l4proto != {{ tcp, udp }} return\n    \
         ip daddr {{ {SKIP4} }} return\n    \
         ip6 daddr {{ {SKIP6} }} return\n    \
         fib daddr type {{ local, broadcast, multicast }} return\n    \
         ip saddr != {{ {LAN4} }} return\n    \
         ip6 saddr != {{ {LAN6} }} return\n    \
         udp dport {{ 67, 68, 546, 547 }} return\n\
         {diverts}  }}\n}}\n"
    )
}

/// Refuse if anything of ours is already there, then add the table and the
/// route. A partial failure undoes exactly what was added.
pub(crate) fn install(ports: Ports) -> Result<Installed> {
    install_with(cmd::run_with_input, ports)
}

fn install_with(
    mut run: impl FnMut(&str, &[&str], &str) -> Result<String>,
    ports: Ports,
) -> Result<Installed> {
    let families: &[&str] = match ports.v6 {
        Some(_) => &["-4", "-6"],
        None => &["-4"],
    };
    ruleset::preflight(&ENTRIES, |bin, args| run(bin, args, ""), families)?;
    let table = ENTRIES.route_table.to_string();
    let pref = ENTRIES.pref.to_string();
    let mark = format!("{MARK:#x}");
    let mut installed = Installed::default();
    let result: Result<()> = (|| {
        // The route first: a diverted packet must have somewhere to go.
        for &family in families {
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
        run("nft", &["-f", "-"], &script(ports))?;
        installed.record("nft", &["delete", "table", "inet", TABLE]);
        Ok(())
    })();
    if let Err(err) = result {
        if let Err(rollback) = installed.stop(|bin, args| run(bin, args, "")) {
            return Err(err.context(format!("gateway rollback failed: {rollback:#}")));
        }
        return Err(err);
    }
    Ok(installed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::redirect::nft::stale;

    const PORTS: Ports = Ports {
        tcp4: 40001,
        udp4: 40002,
        v6: Some((40003, 40004)),
    };

    #[test]
    fn only_private_sources_headed_elsewhere_are_diverted() {
        let text = script(PORTS);
        let order = |needle: &str| text.find(needle).unwrap_or_else(|| panic!("{needle}"));
        for guard in [
            "iifname \"lo\" return",
            "fib daddr type { local, broadcast, multicast } return",
            "ip saddr != {",
            "ip6 saddr != {",
            "127.0.0.0/8",
        ] {
            assert!(order(guard) < order("tproxy"), "{guard}");
        }
        assert!(!text.contains("hook output"), "this machine is left alone");
        assert!(!script(Ports { v6: None, ..PORTS }).contains("tproxy ip6"));
    }

    #[test]
    fn leftovers_are_recognised_by_protocol() {
        let targets = stale::targets(&script(PORTS));
        let found: Vec<_> = targets.iter().map(|t| (t.udp, t.port)).collect();
        assert_eq!(
            found,
            [(false, 40001), (true, 40002), (false, 40003), (true, 40004)]
        );
    }

    #[test]
    fn a_failed_table_leaves_no_route_behind() {
        let mut ran = Vec::new();
        let result = install_with(
            |bin, args, _| {
                ran.push(format!("{bin} {}", args.join(" ")));
                anyhow::ensure!(args != ["-f", "-"], "no tproxy");
                Ok(String::new())
            },
            Ports { v6: None, ..PORTS },
        );
        assert!(result.is_err());
        assert!(ran.ends_with(&[
            "nft -f -".to_owned(),
            "ip -4 rule del pref 1896 fwmark 0x1896 lookup 1896".to_owned(),
            "ip -4 route del local default dev lo table 1896".to_owned(),
        ]));
    }
}
