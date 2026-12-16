//! The nftables table and policy routes behind the Linux redirect engine.
//!
//! Locally started TCP is NAT-redirected to our loopback listeners; UDP is
//! marked, looped back through `lo` by a policy route and handed to our
//! TPROXY sockets. Our own sockets carry [`BYPASS_MARK`] and are never caught.

use crate::redirect::cmd;
use anyhow::Result;

/// Name of our nftables table (family `inet`).
pub(crate) const TABLE: &str = "proxyfilter";
/// Mark on our own upstream and reply sockets; the TUN engine uses the same one.
pub(crate) const BYPASS_MARK: u32 = 0x1898;
/// Mark that sends app UDP through the local-delivery table.
pub(crate) const UDP_MARK: u32 = 0x1897;
/// Policy routing table and rule preference for marked UDP.
pub(crate) const ROUTE_TABLE: u32 = 1897;
pub(crate) const RULE_PREF: u32 = 1897;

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
    let skip = format!(
        "    meta mark {BYPASS_MARK:#x} return\n    \
         ip daddr {{ {SKIP4} }} return\n    \
         ip6 daddr {{ {SKIP6} }} return\n    \
         fib daddr type {{ local, broadcast, multicast }} return\n"
    );
    format!(
        "table inet {TABLE} {{\n  \
         chain nat_out {{\n    type nat hook output priority -100; policy accept;\n{skip}{tcp}  }}\n  \
         chain mark_out {{\n    type route hook output priority -150; policy accept;\n{skip}    \
         meta l4proto udp meta mark set {UDP_MARK:#x}\n  }}\n  \
         chain divert {{\n    type filter hook prerouting priority -150; policy accept;\n    \
         iifname != \"lo\" return\n{tproxy}  }}\n}}\n"
    )
}

/// Install the table and the local-delivery routes. Leftovers from a crashed
/// run are removed first; on error nothing of ours stays behind.
pub(crate) fn install(ports: Ports) -> Result<()> {
    remove();
    let result = (|| {
        cmd::run_with_input("nft", &["-f", "-"], &script(ports))?;
        for family in families(ports) {
            cmd::run(
                "ip",
                &[
                    family,
                    "route",
                    "replace",
                    "local",
                    "default",
                    "dev",
                    "lo",
                    "table",
                    &ROUTE_TABLE.to_string(),
                ],
            )?;
            cmd::run(
                "ip",
                &[
                    family,
                    "rule",
                    "add",
                    "pref",
                    &RULE_PREF.to_string(),
                    "fwmark",
                    &format!("{UDP_MARK:#x}"),
                    "lookup",
                    &ROUTE_TABLE.to_string(),
                ],
            )?;
        }
        Ok(())
    })();
    if result.is_err() {
        remove();
    }
    result
}

/// Remove everything [`install`] adds. Safe to call when nothing is installed.
pub(crate) fn remove() {
    let _ = cmd::run("nft", &["delete", "table", "inet", TABLE]);
    for family in ["-4", "-6"] {
        // A crashed run can leave several copies of the rule.
        for _ in 0..8 {
            if cmd::run(
                "ip",
                &[family, "rule", "del", "pref", &RULE_PREF.to_string()],
            )
            .is_err()
            {
                break;
            }
        }
        let _ = cmd::run(
            "ip",
            &[family, "route", "flush", "table", &ROUTE_TABLE.to_string()],
        );
    }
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
mod tests {
    use super::*;

    #[test]
    fn script_redirects_tcp_and_diverts_marked_udp_per_family() {
        let text = script(Ports {
            tcp4: 4001,
            tcp6: Some(4002),
            udp4: 4003,
            udp6: Some(4004),
        });
        assert!(text.contains("meta nfproto ipv4 meta l4proto tcp redirect to :4001"));
        assert!(text.contains("meta nfproto ipv6 meta l4proto tcp redirect to :4002"));
        assert!(text.contains("tproxy ip to 127.0.0.1:4003 accept"));
        assert!(text.contains("tproxy ip6 to [::1]:4004 accept"));
        // Our own marked sockets leave both output chains before any redirect.
        for chain in ["nat_out", "mark_out"] {
            let body = text.split(&format!("chain {chain}")).nth(1).unwrap();
            let bypass = body.find("meta mark 0x1898 return").unwrap();
            let action = body
                .find("redirect")
                .or_else(|| body.find("mark set"))
                .unwrap();
            assert!(bypass < action);
        }
    }

    #[test]
    fn script_without_ipv6_ports_has_no_ipv6_redirect() {
        let text = script(Ports {
            tcp4: 1,
            tcp6: None,
            udp4: 2,
            udp6: None,
        });
        assert!(!text.contains("nfproto ipv6"));
        assert_eq!(
            families(Ports {
                tcp4: 1,
                tcp6: None,
                udp4: 2,
                udp6: None
            }),
            ["-4"]
        );
    }
}
