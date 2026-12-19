//! Byte layouts shared with the driver; see `windows/wfp-redirect/driver/shared.h`.
//! Off Windows only the unit tests use it.
#![cfg_attr(not(windows), allow(dead_code))]

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

pub(crate) const DEVICE_PATH: &str = r"\\.\ProxyFilterRedirect";
pub(crate) const SERVICE_NAME: &str = "ProxyFilterRedirect";
pub(crate) const PROTOCOL_VERSION: u32 = 1;
pub(crate) const IOCTL_START: u32 = 0x0012_A000;
pub(crate) const IOCTL_STOP: u32 = 0x0012_A004;
pub(crate) const CONTEXT_MAGIC: u32 = 0x5246_5850;
pub(crate) const CONTEXT_LEN: usize = 32;

/// `CTL_CODE(FILE_DEVICE_NETWORK, function, METHOD_BUFFERED, FILE_WRITE_ACCESS)`.
#[allow(dead_code)]
const fn ctl_code(function: u32) -> u32 {
    (0x12 << 16) | (2 << 14) | (function << 2)
}

/// `PFR_START`: version, then the IPv4 and IPv6 listener ports.
#[allow(dead_code)]
pub(crate) fn start_request(port4: u16, port6: u16) -> [u8; 8] {
    let mut out = [0u8; 8];
    out[..4].copy_from_slice(&PROTOCOL_VERSION.to_le_bytes());
    out[4..6].copy_from_slice(&port4.to_le_bytes());
    out[6..8].copy_from_slice(&port6.to_le_bytes());
    out
}

/// `PFR_CONTEXT` as read from an accepted socket.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Context {
    pub pid: u32,
    pub dst: SocketAddr,
}

impl Context {
    pub(crate) fn parse(raw: &[u8]) -> Option<Self> {
        if raw.len() < CONTEXT_LEN {
            return None;
        }
        let u32_at = |i: usize| u32::from_le_bytes(raw[i..i + 4].try_into().unwrap());
        let u16_at = |i: usize| u16::from_le_bytes(raw[i..i + 2].try_into().unwrap());
        if u32_at(0) != CONTEXT_MAGIC || u32::from(u16_at(4)) != PROTOCOL_VERSION {
            return None;
        }
        let ip = match u16_at(6) {
            4 => IpAddr::V4(Ipv4Addr::new(raw[16], raw[17], raw[18], raw[19])),
            6 => IpAddr::V6(Ipv6Addr::from(<[u8; 16]>::try_from(&raw[16..32]).ok()?)),
            _ => return None,
        };
        let port = u16_at(12);
        (port != 0).then_some(Self {
            pid: u32_at(8),
            dst: SocketAddr::new(ip.to_canonical(), port),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ioctl_codes_match_the_driver_header() {
        assert_eq!(ctl_code(0x800), IOCTL_START);
        assert_eq!(ctl_code(0x801), IOCTL_STOP);
        assert_eq!(
            start_request(4001, 4002),
            [1, 0, 0, 0, 0xa1, 0x0f, 0xa2, 0x0f]
        );
    }

    #[test]
    fn context_parses_both_families_and_rejects_garbage() {
        let mut raw = [0u8; CONTEXT_LEN];
        raw[..4].copy_from_slice(&CONTEXT_MAGIC.to_le_bytes());
        raw[4..6].copy_from_slice(&1u16.to_le_bytes());
        raw[6..8].copy_from_slice(&4u16.to_le_bytes());
        raw[8..12].copy_from_slice(&5150u32.to_le_bytes());
        raw[12..14].copy_from_slice(&443u16.to_le_bytes());
        raw[16..20].copy_from_slice(&[93, 184, 216, 34]);
        assert_eq!(
            Context::parse(&raw),
            Some(Context {
                pid: 5150,
                dst: "93.184.216.34:443".parse().unwrap()
            })
        );
        let mut v6 = raw;
        v6[6..8].copy_from_slice(&6u16.to_le_bytes());
        v6[16..32].copy_from_slice(&"2001:db8::1".parse::<Ipv6Addr>().unwrap().octets());
        assert_eq!(
            Context::parse(&v6).unwrap().dst,
            "[2001:db8::1]:443".parse().unwrap()
        );
        let mut mapped = raw;
        mapped[6..8].copy_from_slice(&6u16.to_le_bytes());
        mapped[16..32]
            .copy_from_slice(&"::ffff:93.184.216.34".parse::<Ipv6Addr>().unwrap().octets());
        assert_eq!(
            Context::parse(&mapped).unwrap().dst,
            "93.184.216.34:443".parse().unwrap()
        );
        let mut bad = raw;
        bad[0] = 0;
        assert_eq!(Context::parse(&bad), None);
        assert_eq!(Context::parse(&raw[..20]), None);
    }
}
