//! Removal of temporary kernel routes: the Windows TUN bypass routes, and what
//! a killed run of the retired NIC-pinning mode left on any system. Nothing
//! here adds a route.

#[cfg(any(target_os = "linux", target_os = "macos", test))]
pub(crate) mod unix {
    use ipnet::IpNet;
    use std::net::IpAddr;

    /// Route protocol number that marked the retired mode's routes as ours. No
    /// routing daemon uses it, so they can be found without a saved list.
    pub(crate) const LINUX_ROUTE_PROTO: &str = "152";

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

    /// `ip -4 route del 10.20.0.0/16 via 192.168.42.1 dev wlan1 proto 152
    /// metric 1`, so only the exact entry that was added is removed.
    pub(crate) fn linux_delete(
        prefix: &IpNet,
        if_name: &str,
        gateway: Option<&str>,
    ) -> Vec<String> {
        let family = match prefix {
            IpNet::V4(_) => "-4",
            IpNet::V6(_) => "-6",
        };
        let mut argv: Vec<String> = ["ip", family, "route", "del"].map(str::to_owned).into();
        argv.push(prefix.trunc().to_string());
        if let Some(gw) = same_family(prefix, gateway) {
            argv.extend(["via".into(), gw]);
        }
        argv.extend(["dev", if_name, "proto", LINUX_ROUTE_PROTO, "metric", "1"].map(str::to_owned));
        argv
    }

    /// `route -n delete -inet -net 10.20.0.0/16 192.168.42.1`, or
    /// `-interface en1` when the NIC had no gateway of that family.
    pub(crate) fn macos_delete(
        prefix: &IpNet,
        if_name: &str,
        gateway: Option<&str>,
    ) -> Vec<String> {
        let family = match prefix {
            IpNet::V4(_) => "-inet",
            IpNet::V6(_) => "-inet6",
        };
        let mut argv: Vec<String> = ["route", "-n", "delete", family, "-net"]
            .map(str::to_owned)
            .into();
        argv.push(prefix.trunc().to_string());
        match same_family(prefix, gateway) {
            Some(gw) => argv.push(gw),
            None => argv.extend(["-interface".into(), if_name.into()]),
        }
        argv
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(crate) use runtime::*;

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    mod runtime {
        use super::*;
        use crate::unix_command::system_tool;

        /// Name of the saved route list a killed run leaves for the next start.
        const SAVED: &str = "directnic-routes";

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

        /// Delete the routes a previous run saved and never removed. Entries
        /// whose deletion failed for reasons other than absence are kept.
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
                        "leftover route skipped due to invalid gateway"
                    );
                    continue;
                }
                let delete = if cfg!(target_os = "linux") {
                    linux_delete
                } else {
                    macos_delete
                };
                let argv = delete(&entry.prefix, &entry.nic, entry.gateway.as_deref());
                match system_tool(&argv[0], &argv[1..], &[]) {
                    Ok(out) if out.status.success() => removed = true,
                    Ok(out) if route_missing(&out.stderr) => {}
                    Ok(out) => {
                        tracing::warn!(
                            prefix = %entry.prefix,
                            stderr = %String::from_utf8_lossy(&out.stderr).trim(),
                            "leftover route kept for retry"
                        );
                        remaining.push(entry);
                    }
                    Err(err) => {
                        tracing::warn!(prefix = %entry.prefix, %err, "leftover route kept for retry");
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
                let any = shown
                    .is_ok_and(|out| out.status.success() && !out.stdout.trim_ascii().is_empty());
                if !any {
                    continue;
                }
                let flush = [
                    family,
                    "route",
                    "flush",
                    "table",
                    "all",
                    "proto",
                    LINUX_ROUTE_PROTO,
                ];
                match system_tool("ip", flush, &[]) {
                    Ok(out) if out.status.success() => removed = true,
                    Ok(out) => tracing::warn!(
                        family,
                        stderr = %String::from_utf8_lossy(&out.stderr).trim(),
                        "failed to flush marked routes"
                    ),
                    Err(err) => tracing::warn!(family, %err, "failed to flush marked routes"),
                }
            }
            removed
        }
    }
}

#[cfg(windows)]
pub(crate) mod windows {
    use ipnet::IpNet;
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
    use windows::Win32::Foundation::{ERROR_NOT_FOUND, ERROR_SUCCESS};
    use windows::Win32::NetworkManagement::IpHelper::{
        DeleteIpForwardEntry2, InitializeIpForwardEntry, MIB_IPFORWARD_ROW2,
    };
    use windows::Win32::NetworkManagement::Ndis::NET_LUID_LH;
    use windows::Win32::Networking::WinSock::{
        AF_INET, AF_INET6, IN6_ADDR, IN6_ADDR_0, IN_ADDR, IN_ADDR_0, SOCKADDR_IN, SOCKADDR_IN6,
        SOCKADDR_IN6_0, SOCKADDR_INET,
    };

    pub(crate) fn sockaddr_v4(ip: Ipv4Addr) -> SOCKADDR_INET {
        let mut addr = SOCKADDR_INET::default();
        addr.Ipv4 = SOCKADDR_IN {
            sin_family: AF_INET,
            sin_port: 0,
            sin_addr: IN_ADDR {
                S_un: IN_ADDR_0 {
                    S_addr: u32::from_ne_bytes(ip.octets()),
                },
            },
            sin_zero: [0; 8],
        };
        addr
    }

    pub(crate) fn sockaddr_v6(ip: Ipv6Addr) -> SOCKADDR_INET {
        let mut addr = SOCKADDR_INET::default();
        addr.Ipv6 = SOCKADDR_IN6 {
            sin6_family: AF_INET6,
            sin6_port: 0,
            sin6_flowinfo: 0,
            sin6_addr: IN6_ADDR {
                u: IN6_ADDR_0 { Byte: ip.octets() },
            },
            Anonymous: SOCKADDR_IN6_0 { sin6_scope_id: 0 },
        };
        addr
    }

    const SAVED: &str = "directnic-routes";

    /// The route row that `entry` describes, with the key fields a delete matches.
    pub(crate) fn row_of(entry: &crate::leftovers::RouteEntry) -> Option<MIB_IPFORWARD_ROW2> {
        let luid: u64 = entry.nic.parse().ok().filter(|&l| l != 0)?;
        let mut row = MIB_IPFORWARD_ROW2::default();
        unsafe { InitializeIpForwardEntry(&mut row) };
        row.InterfaceLuid = NET_LUID_LH { Value: luid };
        let gw_ip = entry
            .gateway
            .as_deref()
            .and_then(|g| g.split('%').next()?.parse::<IpAddr>().ok());
        match entry.prefix {
            IpNet::V4(v4) => {
                row.DestinationPrefix.Prefix = sockaddr_v4(v4.network());
                row.DestinationPrefix.PrefixLength = v4.prefix_len();
                row.NextHop = sockaddr_v4(match gw_ip {
                    Some(IpAddr::V4(gw)) => gw,
                    _ => Ipv4Addr::UNSPECIFIED,
                });
            }
            IpNet::V6(v6) => {
                row.DestinationPrefix.Prefix = sockaddr_v6(v6.network());
                row.DestinationPrefix.PrefixLength = v6.prefix_len();
                row.NextHop = sockaddr_v6(match gw_ip {
                    Some(IpAddr::V6(gw)) => gw,
                    _ => Ipv6Addr::UNSPECIFIED,
                });
            }
        }
        Some(row)
    }

    /// Delete the routes of list `name` that a previous run never removed.
    /// Entries whose deletion failed for reasons other than absence are kept.
    pub(crate) fn undo_list(name: &str) -> bool {
        let saved = crate::leftovers::routes::load(name);
        if saved.is_empty() {
            return false;
        }
        let mut removed = false;
        let mut remaining = Vec::new();
        for entry in saved {
            if let Some(row) = row_of(&entry) {
                let rc = unsafe { DeleteIpForwardEntry2(&row) };
                if rc == ERROR_SUCCESS {
                    removed = true;
                } else if rc != ERROR_NOT_FOUND {
                    tracing::warn!(
                        prefix = %entry.prefix,
                        code = rc.0,
                        "leftover Windows route kept for retry"
                    );
                    remaining.push(entry);
                }
            }
        }
        crate::leftovers::routes::record(name, &remaining);
        removed
    }

    pub(crate) fn undo_saved() -> bool {
        undo_list(SAVED)
    }
}

#[cfg(test)]
mod tests {
    use super::unix::{linux_delete, macos_delete};
    use ipnet::IpNet;

    fn net(s: &str) -> IpNet {
        s.parse().unwrap()
    }

    #[test]
    fn linux_delete_names_only_the_entry_that_was_added() {
        let argv = linux_delete(&net("10.20.3.4/16"), "wlan1", Some("192.168.42.1"));
        assert_eq!(
            argv.join(" "),
            "ip -4 route del 10.20.0.0/16 via 192.168.42.1 dev wlan1 proto 152 metric 1"
        );
        let argv = linux_delete(&net("2001:db8::/32"), "eth1", Some("192.168.1.1"));
        assert_eq!(
            argv.join(" "),
            "ip -6 route del 2001:db8::/32 dev eth1 proto 152 metric 1"
        );
    }

    #[test]
    fn macos_delete_uses_the_gateway_or_the_interface() {
        let argv = macos_delete(&net("10.20.0.0/16"), "en1", Some("192.168.42.1"));
        assert_eq!(
            argv.join(" "),
            "route -n delete -inet -net 10.20.0.0/16 192.168.42.1"
        );
        let argv = macos_delete(&net("2001:db8::/32"), "utun5", None);
        assert_eq!(
            argv.join(" "),
            "route -n delete -inet6 -net 2001:db8::/32 -interface utun5"
        );
    }
}
