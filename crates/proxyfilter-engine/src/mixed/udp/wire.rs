//! SOCKS5 UDP framing. A complete frame is required before learning a source port.
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub(crate) struct Target {
    pub host: String,
    pub port: u16,
}

impl Target {
    pub fn ip(&self) -> Option<IpAddr> {
        self.host.parse().ok()
    }

    // One connected upstream relay per destination. A proxy may replace a
    // domain with its resolved address; never resolve it locally to compare.
    pub fn accepts_reply(&self, other: &Self) -> bool {
        self.port == other.port && (self == other || (self.ip().is_none() && other.ip().is_some()))
    }
}

pub(crate) struct Datagram<'a> {
    pub target: Target,
    pub payload: &'a [u8],
}

impl<'a> Datagram<'a> {
    /// Parse a client-facing SOCKS5 UDP datagram and restore any FakeIP target
    /// back to its mapped domain (dropping unmapped FakeIP addresses).
    pub fn parse(raw: &'a [u8]) -> Option<Self> {
        let parsed = Self::parse_raw(raw)?;
        // FakeIP destinations are restored to their domain; unmapped ones are dropped.
        let host = match parsed.target.host.parse::<IpAddr>() {
            Ok(ip) => match crate::dns::restore(crate::dns::current().as_deref(), ip) {
                crate::dns::FakeLookup::Domain(domain) => domain,
                crate::dns::FakeLookup::Unmapped => return None,
                crate::dns::FakeLookup::NotFake => parsed.target.host,
            },
            Err(_) => parsed.target.host,
        };
        Some(Self {
            target: Target {
                host,
                port: parsed.target.port,
            },
            payload: parsed.payload,
        })
    }

    /// Parse a SOCKS5 UDP datagram without FakeIP reverse lookup (for upstream replies).
    pub fn parse_raw(raw: &'a [u8]) -> Option<Self> {
        // RFC 1928 §7: drop any nonzero FRAG when reassembly isn't supported.
        let (host, tail) = match raw.strip_prefix(&[0, 0, 0])? {
            [1, a, b, c, d, rest @ ..] => (Ipv4Addr::new(*a, *b, *c, *d).to_string(), rest),
            [4, data @ ..] => {
                let octets: [u8; 16] = data.get(..16)?.try_into().ok()?;
                let ip = IpAddr::V6(Ipv6Addr::from(octets)).to_canonical();
                (ip.to_string(), &data[16..])
            }
            [3, len, data @ ..] => {
                let name = std::str::from_utf8(data.get(..*len as usize)?).ok()?;
                let mut endpoint = super::super::Endpoint::new(name, 0).ok()?;
                if endpoint.host.ends_with('.') {
                    endpoint.host.pop();
                }
                (endpoint.host, &data[*len as usize..])
            }
            _ => return None,
        };
        let [hi, lo, payload @ ..] = tail else {
            return None;
        };
        let port = u16::from_be_bytes([*hi, *lo]);
        (port != 0).then_some(Self {
            target: Target { host, port },
            payload,
        })
    }
}

/// Return `true` when `raw` does not already carry the canonical SOCKS5 UDP
/// address encoding for `target` (for example, a client-sent IPv4-mapped IPv6
/// `ATYP=4 ::ffff:a.b.c.d` frame or a FakeIP restored to a domain).
pub(crate) fn needs_canonical_header(raw: &[u8], target: &Target) -> bool {
    match raw.get(3) {
        Some(&1) => target.ip().is_none_or(|ip| ip.is_ipv6()),
        Some(&3) => target.ip().is_some(),
        Some(&4) => target.ip().is_none_or(|ip| ip.is_ipv4()),
        _ => true,
    }
}

/// Encode a SOCKS5 UDP target (IPv4, IPv6, or domain name).
pub(crate) fn target_header(target: &Target) -> Option<Vec<u8>> {
    if target.port == 0 {
        return None;
    }
    if let Some(ip) = target.ip() {
        return Some(header(SocketAddr::new(ip, target.port)));
    }
    let host = target.host.trim_end_matches('.');
    if host.is_empty()
        || host.len() > 255
        || host
            .bytes()
            .any(|b| b.is_ascii_control() || b.is_ascii_whitespace())
    {
        return None;
    }
    let mut buf = Vec::with_capacity(7 + host.len());
    buf.extend_from_slice(&[0, 0, 0, 3, host.len() as u8]);
    buf.extend_from_slice(host.as_bytes());
    buf.extend_from_slice(&target.port.to_be_bytes());
    Some(buf)
}

/// Encode the actual UDP response source, never the client's requested address.
pub(crate) fn header(addr: SocketAddr) -> Vec<u8> {
    let mut buf = Vec::with_capacity(22);
    buf.extend_from_slice(&[0; 3]);
    match addr.ip().to_canonical() {
        IpAddr::V4(ip) => {
            buf.push(1);
            buf.extend_from_slice(&ip.octets());
        }
        IpAddr::V6(ip) => {
            buf.push(4);
            buf.extend_from_slice(&ip.octets());
        }
    }
    buf.extend_from_slice(&addr.port().to_be_bytes());
    buf
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validate_udp_reply_identity_and_fragmentation() {
        let raw = b"\0\0\0\x03\x08EXAMPLE.\x00\x35data";
        let request = Datagram::parse(raw).unwrap();
        assert_eq!(request.target.host, "example");
        assert_eq!(request.payload, b"data");
        let mut response = header("127.0.0.1:53".parse().unwrap());
        let answer = Datagram::parse(&response).unwrap();
        assert!(request.target.accepts_reply(&answer.target));
        assert!(!answer.target.accepts_reply(&request.target));
        response[9] = 54;
        assert!(!request
            .target
            .accepts_reply(&Datagram::parse(&response).unwrap().target));
        response[9] = 0;
        assert!(Datagram::parse(&response).is_none());
        for i in 0..=3 {
            let mut bad = *raw;
            bad[i] = 0x80;
            assert!(Datagram::parse(&bad).is_none());
        }
    }

    #[test]
    fn target_header_encodes_domains_and_rejects_invalid_targets() {
        let h = target_header(&Target {
            host: "remote.invalid.".into(),
            port: 5353,
        })
        .unwrap();
        let parsed = Datagram::parse(&h).unwrap();
        assert_eq!(parsed.target.host, "remote.invalid");
        assert_eq!(parsed.target.port, 5353);
        assert_eq!(h[3], 3);
        assert!(target_header(&Target {
            host: "".into(),
            port: 53,
        })
        .is_none());
        assert!(target_header(&Target {
            host: "bad host".into(),
            port: 53,
        })
        .is_none());
        assert!(target_header(&Target {
            host: "ok.example".into(),
            port: 0,
        })
        .is_none());
    }

    #[test]
    fn short_frames_and_invalid_hosts_are_dropped() {
        for addr in ["127.0.0.1:11", "[::1]:11", "[::ffff:127.0.0.1]:11"] {
            let addr: SocketAddr = addr.parse().unwrap();
            let buf = header(addr);
            for n in 0..buf.len() {
                assert!(Datagram::parse(&buf[..n]).is_none());
            }
            let frame = Datagram::parse(&buf).unwrap();
            assert_eq!(frame.target.ip(), Some(addr.ip().to_canonical()));
            assert_eq!(frame.target.port, 11);
            assert!(frame.payload.is_empty());
        }
        for name in ["", "a\0b", "a..b", "x:80", "foo/x", "-a", "a-", "a b"] {
            let mut raw = vec![0, 0, 0, 3, name.len() as u8];
            raw.extend_from_slice(name.as_bytes());
            raw.extend_from_slice(&[0, 42]);
            assert!(Datagram::parse(&raw).is_none());
        }
    }

    #[test]
    fn needs_canonical_header_flags_mapped_v6_and_restored_domains() {
        let v4_raw = header("198.51.100.5:19132".parse().unwrap());
        let v4_frame = Datagram::parse(&v4_raw).unwrap();
        assert!(!needs_canonical_header(&v4_raw, &v4_frame.target));

        let v6_raw = header("[2001:db8::5]:19132".parse().unwrap());
        let v6_frame = Datagram::parse(&v6_raw).unwrap();
        assert!(!needs_canonical_header(&v6_raw, &v6_frame.target));

        let domain_raw = b"\0\0\0\x03\x0bexample.org\x00\x35".to_vec();
        let domain_frame = Datagram::parse(&domain_raw).unwrap();
        assert!(!needs_canonical_header(&domain_raw, &domain_frame.target));

        // Raw ATYP=4 carrying IPv4-mapped IPv6 parses to canonical IPv4 and must be re-encoded.
        let mut mapped_raw = vec![0, 0, 0, 4];
        mapped_raw.extend_from_slice(&Ipv4Addr::new(198, 51, 100, 5).to_ipv6_mapped().octets());
        mapped_raw.extend_from_slice(&19132u16.to_be_bytes());
        let mapped_frame = Datagram::parse(&mapped_raw).unwrap();
        assert_eq!(mapped_frame.target.host, "198.51.100.5");
        assert!(needs_canonical_header(&mapped_raw, &mapped_frame.target));

        // FakeIP ATYP=1 restored to domain must be re-encoded as ATYP=3.
        assert!(needs_canonical_header(&v4_raw, &domain_frame.target));
    }
}
