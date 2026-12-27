//! Networks this machine is directly connected to. macOS pins the engine's
//! sockets to the default interface; a destination on a connected network has
//! a narrower route than the tunnel and must keep it, whichever adapter it is.

use std::net::IpAddr;

/// One interface address with its netmask.
struct Network {
    address: IpAddr,
    mask: IpAddr,
}

/// Whether `ip` lies in `network`. A zero mask covers everything and never
/// counts as a connected network.
fn contains(network: &Network, ip: IpAddr) -> bool {
    match (network.address, network.mask, ip.to_canonical()) {
        (IpAddr::V4(address), IpAddr::V4(mask), IpAddr::V4(ip)) => {
            let mask = u32::from(mask);
            mask != 0 && u32::from(address) & mask == u32::from(ip) & mask
        }
        (IpAddr::V6(address), IpAddr::V6(mask), IpAddr::V6(ip)) => {
            let mask = u128::from(mask);
            mask != 0 && u128::from(address) & mask == u128::from(ip) & mask
        }
        _ => false,
    }
}

/// # Safety
/// `addr` is null or points to a socket address of the family it names.
unsafe fn read_ip(addr: *const libc::sockaddr, family: libc::c_int) -> Option<IpAddr> {
    if addr.is_null() {
        return None;
    }
    match family {
        libc::AF_INET => {
            let addr = std::ptr::read_unaligned(addr.cast::<libc::sockaddr_in>());
            Some(IpAddr::from(addr.sin_addr.s_addr.to_ne_bytes()))
        }
        libc::AF_INET6 => {
            let addr = std::ptr::read_unaligned(addr.cast::<libc::sockaddr_in6>());
            Some(IpAddr::from(addr.sin6_addr.s6_addr))
        }
        _ => None,
    }
}

/// Addresses of the interfaces that are up, leaving out loopback and
/// point-to-point links such as tunnels.
fn connected_networks() -> Vec<Network> {
    let mut out = Vec::new();
    let mut list: *mut libc::ifaddrs = std::ptr::null_mut();
    // SAFETY: `list` receives a chain that is freed below.
    if unsafe { libc::getifaddrs(&mut list) } != 0 {
        return out;
    }
    // SAFETY: the head of the chain `getifaddrs` returned, or null.
    let mut next = unsafe { list.as_ref() };
    while let Some(entry) = next {
        // SAFETY: each link is another node of the same chain, or null.
        next = unsafe { entry.ifa_next.as_ref() };
        let flags = entry.ifa_flags as libc::c_int;
        if flags & libc::IFF_UP == 0
            || flags & (libc::IFF_LOOPBACK | libc::IFF_POINTOPOINT) != 0
            || entry.ifa_addr.is_null()
        {
            continue;
        }
        // SAFETY: checked non-null; every sockaddr starts with its family.
        let family = libc::c_int::from(unsafe { (*entry.ifa_addr).sa_family });
        // SAFETY: both point to addresses of the family just read. A netmask
        // may carry no family of its own, so the address decides.
        let pair = unsafe {
            (
                read_ip(entry.ifa_addr, family),
                read_ip(entry.ifa_netmask, family),
            )
        };
        if let (Some(address), Some(mask)) = pair {
            out.push(Network { address, mask });
        }
    }
    // SAFETY: `list` came from a successful `getifaddrs` and is not used again.
    unsafe { libc::freeifaddrs(list) };
    out
}

/// Whether `ip` is on a network one of this machine's adapters is part of.
pub(super) fn on_connected_network(ip: IpAddr) -> bool {
    connected_networks().iter().any(|n| contains(n, ip))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn network(address: &str, mask: &str) -> Network {
        Network {
            address: address.parse().unwrap(),
            mask: mask.parse().unwrap(),
        }
    }

    #[test]
    fn only_the_adapters_own_subnet_counts() {
        let lan = network("192.168.120.131", "255.255.255.0");
        assert!(contains(&lan, "192.168.120.1".parse().unwrap()));
        assert!(contains(&lan, "::ffff:192.168.120.1".parse().unwrap()));
        assert!(!contains(&lan, "192.168.121.1".parse().unwrap()));
        assert!(!contains(&lan, "8.8.8.8".parse().unwrap()));
        let v6 = network("fd12::5", "ffff:ffff:ffff:ffff::");
        assert!(contains(&v6, "fd12::1".parse().unwrap()));
        assert!(!contains(&v6, "2001:db8::1".parse().unwrap()));
        let none = network("10.0.0.2", "0.0.0.0");
        assert!(!contains(&none, "8.8.8.8".parse().unwrap()));
    }

    #[test]
    fn the_hosts_own_addresses_are_read() {
        // Reads the interface list only; a host may have no such network.
        for network in connected_networks() {
            assert!(on_connected_network(network.address) || network.mask.is_unspecified());
        }
    }
}
