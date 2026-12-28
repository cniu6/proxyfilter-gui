//! Leftovers of a ProxyFilter that was killed before it could undo its setup.
//!
//! A killed process cannot run its undo list, so its table keeps redirecting
//! every TCP connection to a loopback port nobody listens on any more: the
//! whole host loses its network and the next start refuses the occupied table.
//! Before installing, remove only the exact entries this engine adds, and only
//! when nothing serves them. A table whose redirect ports still have a
//! listener belongs to a running instance and is left alone.

use super::ruleset::Entries;
use anyhow::Result;

/// One redirect target in our table: UDP (TPROXY) or TCP, and its port.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Target {
    pub udp: bool,
    pub port: u16,
}

/// Redirect targets named by `nft list table inet proxyfilter`.
pub(crate) fn targets(table: &str) -> Vec<Target> {
    let mut out = Vec::new();
    for line in table.lines() {
        let line = line.trim();
        if let Some(rest) = line.split_once("redirect to :").map(|(_, r)| r) {
            if let Some(port) = leading_port(rest) {
                out.push(Target { udp: false, port });
            }
        } else if let Some((head, rest)) = line.split_once("tproxy ") {
            // `tproxy ip to 127.0.0.1:N` or `tproxy ip6 to [::1]:N`
            if let Some(port) = rest
                .split_whitespace()
                .find(|w| w.contains(':') && w.rsplit_once(':').is_some())
                .and_then(|w| w.rsplit_once(':'))
                .and_then(|(_, p)| leading_port(p))
            {
                let udp = !head.contains("l4proto tcp");
                out.push(Target { udp, port });
            }
        }
    }
    out
}

fn leading_port(text: &str) -> Option<u16> {
    let digits: String = text.chars().take_while(char::is_ascii_digit).collect();
    digits.parse().ok().filter(|p| *p != 0)
}

fn has_table(tables: &str, name: &str) -> bool {
    tables.lines().any(|line| {
        let fields: Vec<&str> = line.split_whitespace().collect();
        fields.get(1) == Some(&"inet") && fields.get(2) == Some(&name)
    })
}

/// Remove a dead instance's table, policy rule and route. Returns whether
/// anything was removed. Never touches entries with another signature.
pub(crate) fn reclaim(
    entries: &Entries,
    mut run: impl FnMut(&str, &[&str]) -> Result<String>,
    listening: impl Fn(Target) -> bool,
) -> Result<bool> {
    let mut removed = false;
    if has_table(&run("nft", &["list", "tables"])?, entries.table) {
        let table = run("nft", &["list", "table", "inet", entries.table])?;
        let targets = targets(&table);
        // No recognisable target, or one still served: not ours to remove.
        if targets.is_empty() || targets.iter().any(|t| listening(*t)) {
            return Ok(false);
        }
        run("nft", &["delete", "table", "inet", entries.table])?;
        removed = true;
    }
    let pref = entries.pref.to_string();
    let table = entries.route_table.to_string();
    let mark = format!("{:#x}", entries.mark);
    for family in ["-4", "-6"] {
        // A host without IPv6 fails the `-6` reads; nothing to clean there.
        let Ok(rules) = run("ip", &["-N", family, "rule", "show"]) else {
            continue;
        };
        let pref_tok = format!("{pref}:");
        let ours = rules.lines().filter(|line| {
            let fields: Vec<&str> = line.split_whitespace().collect();
            fields.as_slice()
                == [
                    pref_tok.as_str(),
                    "from",
                    "all",
                    "fwmark",
                    mark.as_str(),
                    "lookup",
                    table.as_str(),
                ]
        });
        for _ in ours {
            run(
                "ip",
                &[
                    family, "rule", "del", "pref", &pref, "fwmark", &mark, "lookup", &table,
                ],
            )?;
            removed = true;
        }
        if let Ok(routes) = run("ip", &["-N", family, "route", "show", "table", &table]) {
            // `-N` prints the route type as its number: 2 is `local`.
            if routes.lines().any(|l| {
                let l = l.trim_start();
                l.starts_with("local default dev lo ") || l.starts_with("2 default dev lo ")
            }) {
                run(
                    "ip",
                    &[
                        family, "route", "del", "local", "default", "dev", "lo", "table", &table,
                    ],
                )?;
                removed = true;
            }
        }
    }
    Ok(removed)
}

/// Whether a socket of this process's network namespace listens on the port
/// (TCP in LISTEN state, or a bound UDP socket), from `/proc/net`.
pub(crate) fn listening(target: Target) -> bool {
    let (files, state): (&[&str], &str) = if target.udp {
        (&["/proc/net/udp", "/proc/net/udp6"], "07")
    } else {
        (&["/proc/net/tcp", "/proc/net/tcp6"], "0A")
    };
    files.iter().any(|path| {
        std::fs::read_to_string(path)
            .map(|text| table_has_port(&text, target.port, state))
            .unwrap_or(false)
    })
}

fn table_has_port(text: &str, port: u16, state: &str) -> bool {
    let want = format!("{port:04X}");
    text.lines().skip(1).any(|line| {
        let fields: Vec<&str> = line.split_whitespace().collect();
        fields.get(3) == Some(&state)
            && fields
                .get(1)
                .and_then(|local| local.rsplit_once(':'))
                .is_some_and(|(_, p)| p.eq_ignore_ascii_case(&want))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::redirect::nft::ruleset::ENTRIES;

    const DEAD_TABLE: &str = "table inet proxyfilter {\n\
        chain nat_out {\n\
            meta nfproto ipv4 meta l4proto tcp redirect to :46497\n\
        }\n\
        chain divert {\n\
            meta nfproto ipv4 meta l4proto udp meta mark 0x00001897 tproxy ip to 127.0.0.1:52697 accept\n\
            meta nfproto ipv6 meta l4proto udp meta mark 0x00001897 tproxy ip6 to [::1]:52698 accept\n\
        }\n}\n";

    #[test]
    fn reads_every_redirect_target() {
        assert_eq!(
            targets(DEAD_TABLE),
            vec![
                Target {
                    udp: false,
                    port: 46497
                },
                Target {
                    udp: true,
                    port: 52697
                },
                Target {
                    udp: true,
                    port: 52698
                },
            ]
        );
    }

    struct Host {
        tables: String,
        rules4: String,
        routes4: String,
        log: Vec<String>,
    }

    impl Host {
        fn killed() -> Self {
            Self {
                tables: "table inet proxyfilter\ntable ip other\n".into(),
                rules4: "0:\tfrom all lookup local\n1897:\tfrom all fwmark 0x1897 lookup 1897\n32766:\tfrom all lookup main\n".into(),
                routes4: "2 default dev lo scope 254 \n".into(),
                log: Vec::new(),
            }
        }

        fn run(&mut self, bin: &str, args: &[&str]) -> Result<String> {
            let cmd = format!("{bin} {}", args.join(" "));
            let out = match (bin, args) {
                ("nft", ["list", "tables"]) => self.tables.clone(),
                ("nft", ["list", "table", ..]) => DEAD_TABLE.into(),
                ("ip", ["-N", "-4", "rule", "show"]) => self.rules4.clone(),
                ("ip", ["-N", "-4", "route", "show", ..]) => self.routes4.clone(),
                ("ip", ["-N", "-6", ..]) => anyhow::bail!("no ipv6"),
                _ => {
                    self.log.push(cmd);
                    String::new()
                }
            };
            Ok(out)
        }
    }

    #[test]
    fn removes_exactly_our_entries_when_nothing_listens() {
        let mut host = Host::killed();
        let removed = reclaim(&ENTRIES, |b, a| host.run(b, a), |_| false).unwrap();
        assert!(removed);
        assert_eq!(
            host.log,
            [
                "nft delete table inet proxyfilter",
                "ip -4 rule del pref 1897 fwmark 0x1897 lookup 1897",
                "ip -4 route del local default dev lo table 1897",
            ]
        );
    }

    #[test]
    fn leaves_a_running_instance_alone() {
        let mut host = Host::killed();
        let removed = reclaim(&ENTRIES, |b, a| host.run(b, a), |t| t.port == 52697).unwrap();
        assert!(!removed);
        assert!(host.log.is_empty());
    }

    #[test]
    fn foreign_rule_at_our_preference_is_kept() {
        let mut host = Host::killed();
        host.tables = "table ip other\n".into();
        host.rules4 = "1897:\tfrom all fwmark 0x7 lookup 200\n".into();
        host.routes4 = String::new();
        let removed = reclaim(&ENTRIES, |b, a| host.run(b, a), |_| false).unwrap();
        assert!(!removed);
        assert!(host.log.is_empty());
    }

    #[test]
    fn proc_net_listener_rows_are_matched_by_port_and_state() {
        let tcp = "  sl  local_address rem_address   st\n   0: 0100007F:B5A1 00000000:0000 0A 0\n   1: 0100007F:1F90 0100007F:C350 01 0\n";
        assert!(table_has_port(tcp, 0xB5A1, "0A"));
        assert!(!table_has_port(tcp, 0x1F90, "0A"));
    }
}
