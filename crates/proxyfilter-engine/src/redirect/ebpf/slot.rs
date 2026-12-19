//! The slot map: which original destination and process sit behind each
//! 127.a.b.c loopback address (or IPv6 slot address) the hooks hand out.

use super::sys;
use crate::transparent::Intercepted;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::os::fd::OwnedFd;

/// Bytes in one slot map value.
pub(crate) const VALUE_SIZE: usize = 32;

/// One slot map entry: where the app wanted to go, and who asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Slot {
    pub dst: SocketAddr,
    pub pid: u32,
    pub protocol: u32,
}

impl Slot {
    pub(crate) fn parse(v: &[u8; VALUE_SIZE]) -> Option<Self> {
        let port = u16::from_be_bytes([v[16], v[17]]);
        let family = u16::from_ne_bytes([v[18], v[19]]);
        let ip: IpAddr = match i32::from(family) {
            libc::AF_INET => Ipv4Addr::new(v[0], v[1], v[2], v[3]).into(),
            libc::AF_INET6 => Ipv6Addr::from(<[u8; 16]>::try_from(&v[..16]).ok()?).into(),
            _ => return None,
        };
        Some(Self {
            dst: SocketAddr::new(ip, port),
            pid: u32::from_ne_bytes([v[20], v[21], v[22], v[23]]),
            protocol: u32::from_ne_bytes([v[24], v[25], v[26], v[27]]),
        })
    }
}

/// The slot behind a 127.a.b.c address (also IPv4-mapped) or an IPv6 slot
/// address (`fd70:6672:6f78::7fab:cdef`), or `None` for any other address.
pub(crate) fn slot_of(ip: IpAddr) -> Option<u32> {
    match ip {
        IpAddr::V4(v4) if v4.octets()[0] == 127 => {
            let [_, a, b, c] = v4.octets();
            Some(u32::from(a) << 16 | u32::from(b) << 8 | u32::from(c))
        }
        IpAddr::V6(v6) => match v6.octets() {
            [prefix @ .., 0x7f, a, b, c] if prefix == super::progs::SLOT6_PREFIX => {
                Some(u32::from(a) << 16 | u32::from(b) << 8 | u32::from(c))
            }
            _ => v6.to_ipv4_mapped().and_then(|v4| slot_of(v4.into())),
        },
        _ => None,
    }
}

/// Look up the slot a flow arrived on and identify its process.
pub(super) fn identify(
    map: &OwnedFd,
    src: SocketAddr,
    local: SocketAddr,
    protocol: u32,
) -> Option<Intercepted> {
    let slot =
        sys::lookup::<VALUE_SIZE>(map, slot_of(local.ip())?).and_then(|v| Slot::parse(&v))?;
    if slot.protocol != protocol || (slot.pid != 0 && slot.pid == std::process::id()) {
        return None;
    }
    let owner = (slot.pid != 0)
        .then(|| crate::process::process_by_pid(slot.pid, ""))
        .flatten();
    Some(Intercepted {
        src,
        dst: SocketAddr::new(slot.dst.ip().to_canonical(), slot.dst.port()),
        domain: None,
        owner,
        local: Some(local),
    })
}

/// Combine a kernel 64-bit socket cookie and our listener's host-order port
/// into the `u64` key stored in the native-IPv6 eBPF map.
pub(crate) fn v6_cookie_key(cookie: u64, host_port: u16) -> u64 {
    cookie ^ (u64::from(host_port.to_be()) << 48)
}

/// Look up a redirected native-IPv6 flow by its client socket cookie and port.
pub(super) fn identify_v6(
    map6: &OwnedFd,
    cookie: u64,
    src: SocketAddr,
    local: SocketAddr,
    protocol: u32,
) -> Option<Intercepted> {
    let key = v6_cookie_key(cookie, local.port());
    let slot = sys::lookup_u64::<VALUE_SIZE>(map6, key).and_then(|v| Slot::parse(&v))?;
    if slot.protocol != protocol || (slot.pid != 0 && slot.pid == std::process::id()) {
        return None;
    }
    let owner = (slot.pid != 0)
        .then(|| crate::process::process_by_pid(slot.pid, ""))
        .flatten();
    Some(Intercepted {
        src,
        dst: SocketAddr::new(slot.dst.ip().to_canonical(), slot.dst.port()),
        domain: None,
        owner,
        local: Some(local),
    })
}
