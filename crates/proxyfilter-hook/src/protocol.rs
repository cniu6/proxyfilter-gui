//! One request and one reply on a named pipe (Unix socket on Linux), per
//! connection a hooked program opens. The engine compiles this same file, so both sides always agree.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

/// Where a running engine listens. No server there means no engine, and the
/// program connects as it would without the hook.
pub const PIPE_NAME: &str = r"\\.\pipe\ProxyFilterGUI-hook";
/// The same on Linux: a Unix socket in the abstract namespace.
pub const SOCKET_NAME: &str = "proxyfilter-hook";

const MAGIC: [u8; 4] = *b"PFH1";
pub const REQUEST_LEN: usize = 4 + 4 + 2 + 2 + 1 + 16;
pub const REPLY_LEN: usize = 4 + 1 + 2;

/// "I am about to connect from `src_port` and wanted to reach `dst`."
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Request {
    pub pid: u32,
    /// Local port the socket is bound to; the engine knows the connection by it.
    pub src_port: u16,
    /// Never IPv4-mapped: a dual-stack socket's IPv4 destination is sent as IPv4.
    pub dst: SocketAddr,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reply {
    /// Connect to this loopback port instead.
    Redirect(u16),
    /// Connect as asked.
    Pass,
}

impl Request {
    pub fn encode(&self) -> [u8; REQUEST_LEN] {
        let mut out = [0u8; REQUEST_LEN];
        out[..4].copy_from_slice(&MAGIC);
        out[4..8].copy_from_slice(&self.pid.to_le_bytes());
        out[8..10].copy_from_slice(&self.src_port.to_le_bytes());
        out[10..12].copy_from_slice(&self.dst.port().to_le_bytes());
        match self.dst.ip() {
            IpAddr::V4(ip) => {
                out[12] = 4;
                out[13..17].copy_from_slice(&ip.octets());
            }
            IpAddr::V6(ip) => {
                out[12] = 6;
                out[13..29].copy_from_slice(&ip.octets());
            }
        }
        out
    }

    pub fn decode(bytes: &[u8]) -> Option<Self> {
        if bytes.len() != REQUEST_LEN || bytes[..4] != MAGIC {
            return None;
        }
        let pid = u32::from_le_bytes(bytes[4..8].try_into().ok()?);
        let src_port = u16::from_le_bytes(bytes[8..10].try_into().ok()?);
        let port = u16::from_le_bytes(bytes[10..12].try_into().ok()?);
        let ip = match bytes[12] {
            4 => IpAddr::V4(Ipv4Addr::from(<[u8; 4]>::try_from(&bytes[13..17]).ok()?)),
            6 => IpAddr::V6(Ipv6Addr::from(<[u8; 16]>::try_from(&bytes[13..29]).ok()?)),
            _ => return None,
        };
        (pid != 0 && src_port != 0 && port != 0).then_some(Self {
            pid,
            src_port,
            dst: SocketAddr::new(ip, port),
        })
    }
}

impl Reply {
    pub fn encode(&self) -> [u8; REPLY_LEN] {
        let mut out = [0u8; REPLY_LEN];
        out[..4].copy_from_slice(&MAGIC);
        if let Self::Redirect(port) = self {
            out[4] = 1;
            out[5..7].copy_from_slice(&port.to_le_bytes());
        }
        out
    }

    pub fn decode(bytes: &[u8]) -> Option<Self> {
        if bytes.len() != REPLY_LEN || bytes[..4] != MAGIC {
            return None;
        }
        match bytes[4] {
            0 => Some(Self::Pass),
            1 => {
                let port = u16::from_le_bytes(bytes[5..7].try_into().ok()?);
                (port != 0).then_some(Self::Redirect(port))
            }
            _ => None,
        }
    }
}

/// Destinations the hook leaves alone: this machine, and addresses that only
/// mean something on the local link.
pub fn stays_local(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(ip) => {
            ip.is_loopback()
                || ip.is_unspecified()
                || ip.is_multicast()
                || ip.is_broadcast()
                || ip.is_link_local()
        }
        IpAddr::V6(ip) => {
            ip.is_loopback()
                || ip.is_unspecified()
                || ip.is_multicast()
                || (ip.segments()[0] & 0xffc0) == 0xfe80
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_and_replies_round_trip() {
        for dst in ["203.0.113.7:443", "[2001:db8::1]:80"] {
            let request = Request {
                pid: 4242,
                src_port: 51000,
                dst: dst.parse().unwrap(),
            };
            assert_eq!(Request::decode(&request.encode()), Some(request));
        }
        for reply in [Reply::Pass, Reply::Redirect(40000)] {
            assert_eq!(Reply::decode(&reply.encode()), Some(reply));
        }
    }

    #[test]
    fn damaged_messages_are_refused() {
        let good = Request {
            pid: 1,
            src_port: 2,
            dst: "192.0.2.1:3".parse().unwrap(),
        }
        .encode();
        assert!(Request::decode(&good[1..]).is_none());
        let mut bad = good;
        bad[12] = 9;
        assert!(Request::decode(&bad).is_none());
        bad = good;
        bad[8..10].fill(0);
        assert!(Request::decode(&bad).is_none());
        assert!(Reply::decode(&Reply::Redirect(1).encode()[..4]).is_none());
    }

    #[test]
    fn only_routable_destinations_are_redirected() {
        for ip in [
            "127.0.0.1",
            "::1",
            "::ffff:127.0.0.1",
            "0.0.0.0",
            "169.254.1.1",
            "fe80::1",
            "224.0.0.1",
            "255.255.255.255",
        ] {
            assert!(stays_local(ip.parse().unwrap()), "{ip}");
        }
        for ip in ["203.0.113.7", "10.0.0.1", "2001:db8::1", "::ffff:8.8.8.8"] {
            assert!(!stays_local(ip.parse().unwrap()), "{ip}");
        }
    }
}
