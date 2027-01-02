//! IPv4 subnet directed-broadcast detection for TUN ingress.
//!
//! Applications such as LAN game discovery (for example Minecraft/RakNet) emit
//! UDP packets addressed to subnet broadcast addresses like `172.31.255.255`
//! or `10.24.103.255`. `Ipv4Addr::is_broadcast` only matches
//! `255.255.255.255`, so directed broadcasts otherwise leak into EIM and
//! trigger unreachable send errors and unnecessary WAN socket rebuilds.

use std::net::{IpAddr, Ipv4Addr};
#[cfg(any(windows, unix))]
use std::sync::Mutex;
#[cfg(any(windows, unix))]
use std::time::{Duration, Instant};

#[cfg(any(windows, unix))]
const CACHE_TTL: Duration = Duration::from_secs(5);

/// Compute the IPv4 directed broadcast address for `addr/prefix`.
/// Returns `None` for `/31` (RFC 3021 point-to-point) and `/32` (host route),
/// as well as invalid prefix lengths greater than 32.
pub(crate) fn ipv4_directed_broadcast(addr: Ipv4Addr, prefix: u8) -> Option<Ipv4Addr> {
    if prefix >= 31 {
        return None;
    }
    let mask = if prefix == 0 {
        0u32
    } else {
        u32::MAX << (32 - u32::from(prefix))
    };
    let host_bits = !mask;
    Some(Ipv4Addr::from(u32::from(addr) | host_bits))
}

/// Return `true` if `dst` is the directed broadcast address of the TUN
/// adapter's own IPv4 subnet.
pub(crate) fn is_tun_broadcast(dst: IpAddr, tun_v4: Ipv4Addr, tun_prefix: u8) -> bool {
    match dst.to_canonical() {
        IpAddr::V4(v4) => {
            ipv4_directed_broadcast(tun_v4, tun_prefix).is_some_and(|bcast| v4 == bcast)
        }
        IpAddr::V6(_) => false,
    }
}

/// Return `true` if `dst` matches the directed broadcast address of any live
/// local IPv4 interface subnet (cached for 5 seconds).
pub(crate) fn is_local_broadcast(dst: IpAddr) -> bool {
    let IpAddr::V4(v4) = dst.to_canonical() else {
        return false;
    };
    #[cfg(any(windows, unix))]
    {
        static CACHE: Mutex<Option<(Instant, Vec<Ipv4Addr>)>> = Mutex::new(None);
        let Ok(mut guard) = CACHE.lock() else {
            return false;
        };
        let fresh = guard
            .as_ref()
            .is_some_and(|(at, _)| at.elapsed() < CACHE_TTL);
        if !fresh {
            *guard = Some((Instant::now(), local_ipv4_broadcasts()));
        }
        guard.as_ref().is_some_and(|(_, list)| list.contains(&v4))
    }
    #[cfg(not(any(windows, unix)))]
    {
        let _ = v4;
        false
    }
}

#[cfg(windows)]
fn local_ipv4_broadcasts() -> Vec<Ipv4Addr> {
    use std::mem::{align_of, size_of};
    use windows::Win32::Foundation::{ERROR_BUFFER_OVERFLOW, ERROR_NO_DATA, ERROR_SUCCESS};
    use windows::Win32::NetworkManagement::IpHelper::{
        GetAdaptersAddresses, GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_DNS_SERVER,
        GAA_FLAG_SKIP_FRIENDLY_NAME, GAA_FLAG_SKIP_MULTICAST, IP_ADAPTER_ADDRESSES_LH,
    };
    use windows::Win32::Networking::WinSock::{AF_INET, SOCKADDR_IN};

    const {
        assert!(align_of::<u64>() >= align_of::<IP_ADAPTER_ADDRESSES_LH>());
    }
    let flags = GAA_FLAG_SKIP_ANYCAST
        | GAA_FLAG_SKIP_MULTICAST
        | GAA_FLAG_SKIP_DNS_SERVER
        | GAA_FLAG_SKIP_FRIENDLY_NAME;
    let mut bytes = 16 * 1024u32;
    let mut storage = Vec::<u64>::new();
    for _ in 0..4 {
        if !(1..=16 * 1024 * 1024).contains(&bytes) {
            return Vec::new();
        }
        storage.resize((bytes as usize).div_ceil(size_of::<u64>()), 0);
        let mut cursor = storage.as_mut_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
        let rc = unsafe {
            GetAdaptersAddresses(AF_INET.0.into(), flags, None, Some(cursor), &mut bytes)
        };
        if rc == ERROR_BUFFER_OVERFLOW.0 {
            continue;
        }
        if rc == ERROR_NO_DATA.0 || rc != ERROR_SUCCESS.0 {
            return Vec::new();
        }
        let mut out = Vec::new();
        while let Some(nic) = unsafe { cursor.as_ref() } {
            let mut uptr = nic.FirstUnicastAddress;
            while let Some(unicast) = unsafe { uptr.as_ref() } {
                let sa = unicast.Address.lpSockaddr;
                let len = usize::try_from(unicast.Address.iSockaddrLength).unwrap_or(0);
                if !sa.is_null()
                    && len >= size_of::<SOCKADDR_IN>()
                    && unsafe { (*sa).sa_family } == AF_INET
                {
                    let raw = unsafe { (*sa.cast::<SOCKADDR_IN>()).sin_addr.S_un.S_addr };
                    let ip = Ipv4Addr::from(raw.to_ne_bytes());
                    let prefix = unicast.OnLinkPrefixLength;
                    if !ip.is_loopback() && !ip.is_unspecified() && prefix >= 8 {
                        if let Some(bcast) = ipv4_directed_broadcast(ip, prefix) {
                            if !out.contains(&bcast) {
                                out.push(bcast);
                            }
                        }
                    }
                }
                uptr = unicast.Next;
            }
            cursor = nic.Next;
        }
        return out;
    }
    Vec::new()
}

#[cfg(unix)]
fn local_ipv4_broadcasts() -> Vec<Ipv4Addr> {
    let mut head: *mut libc::ifaddrs = std::ptr::null_mut();
    if unsafe { libc::getifaddrs(&mut head) } != 0 {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut cursor = head;
    while !cursor.is_null() {
        let ifa = unsafe { &*cursor };
        if !ifa.ifa_addr.is_null() && !ifa.ifa_netmask.is_null() {
            let family = unsafe { (*ifa.ifa_addr).sa_family as i32 };
            let mask_family = unsafe { (*ifa.ifa_netmask).sa_family as i32 };
            if family == libc::AF_INET && mask_family == libc::AF_INET {
                let addr = unsafe { (*ifa.ifa_addr.cast::<libc::sockaddr_in>()).sin_addr.s_addr };
                let mask = unsafe {
                    (*ifa.ifa_netmask.cast::<libc::sockaddr_in>())
                        .sin_addr
                        .s_addr
                };
                let ip = Ipv4Addr::from(addr.to_ne_bytes());
                let netmask = u32::from_be_bytes(mask.to_ne_bytes());
                let prefix = netmask.leading_ones() as u8;
                if netmask.leading_ones() + netmask.trailing_zeros() == 32
                    && !ip.is_loopback()
                    && !ip.is_unspecified()
                    && prefix >= 8
                {
                    if let Some(bcast) = ipv4_directed_broadcast(ip, prefix) {
                        if !out.contains(&bcast) {
                            out.push(bcast);
                        }
                    }
                }
            }
        }
        cursor = ifa.ifa_next;
    }
    unsafe { libc::freeifaddrs(head) };
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn computes_subnet_directed_broadcast_and_skips_point_to_point() {
        assert_eq!(
            ipv4_directed_broadcast(Ipv4Addr::new(172, 31, 255, 253), 30),
            Some(Ipv4Addr::new(172, 31, 255, 255))
        );
        assert_eq!(
            ipv4_directed_broadcast(Ipv4Addr::new(172, 28, 50, 12), 20),
            Some(Ipv4Addr::new(172, 28, 63, 255))
        );
        assert_eq!(
            ipv4_directed_broadcast(Ipv4Addr::new(10, 24, 100, 5), 22),
            Some(Ipv4Addr::new(10, 24, 103, 255))
        );
        assert_eq!(
            ipv4_directed_broadcast(Ipv4Addr::new(192, 168, 1, 2), 24),
            Some(Ipv4Addr::new(192, 168, 1, 255))
        );
        assert_eq!(
            ipv4_directed_broadcast(Ipv4Addr::new(192, 0, 2, 0), 31),
            None
        );
        assert_eq!(
            ipv4_directed_broadcast(Ipv4Addr::new(192, 0, 2, 1), 32),
            None
        );
        assert_eq!(
            ipv4_directed_broadcast(Ipv4Addr::new(192, 0, 2, 1), 33),
            None
        );
    }

    #[test]
    fn tun_broadcast_matches_canonical_ipv4_and_ignores_unicast_or_v6() {
        let tun = Ipv4Addr::new(172, 31, 255, 253);
        assert!(is_tun_broadcast("172.31.255.255".parse().unwrap(), tun, 30));
        assert!(is_tun_broadcast(
            "::ffff:172.31.255.255".parse().unwrap(),
            tun,
            30
        ));
        assert!(!is_tun_broadcast(
            "172.31.255.254".parse().unwrap(),
            tun,
            30
        ));
        assert!(!is_tun_broadcast("2001:db8::1".parse().unwrap(), tun, 30));
    }
}
