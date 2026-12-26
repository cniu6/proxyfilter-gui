//! Resolver addresses as users write them: plain `ip[:port]`, or a
//! DNS-over-HTTPS `https://host[:port]/path`.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

/// Resolvers one node may list.
pub const MAX_NODE_DNS: usize = 4;
/// DoH addresses the global setting may list.
pub const MAX_DOH_URLS: usize = 8;
/// Longest accepted DoH address.
const MAX_URL_BYTES: usize = 255;

/// A DNS-over-HTTPS server.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct DohUrl {
    /// Name or IP literal without brackets; also the TLS server name.
    pub host: String,
    pub port: u16,
    /// Request path (and query), starting with `/`.
    pub path: String,
}

impl DohUrl {
    /// The host's address when it is written as a number, so no lookup is needed.
    pub fn ip(&self) -> Option<IpAddr> {
        self.host.parse().ok()
    }

    /// `Host` / `:authority` value.
    pub fn authority(&self) -> String {
        let host = if self.host.contains(':') {
            format!("[{}]", self.host)
        } else {
            self.host.clone()
        };
        if self.port == 443 {
            host
        } else {
            format!("{host}:{}", self.port)
        }
    }
}

/// One resolver to ask.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum DnsUpstream {
    /// UDP, retried over TCP when truncated.
    Plain(SocketAddr),
    Https(DohUrl),
}

impl DnsUpstream {
    /// The server's address when no name has to be looked up first.
    pub fn ip(&self) -> Option<IpAddr> {
        match self {
            Self::Plain(addr) => Some(addr.ip()),
            Self::Https(url) => url.ip(),
        }
    }

    /// A port and address a query can actually be sent to.
    pub fn is_usable(&self) -> bool {
        let port = match self {
            Self::Plain(addr) => addr.port(),
            Self::Https(url) => url.port,
        };
        port != 0
            && self.ip().is_none_or(|ip| {
                let ip = ip.to_canonical();
                !ip.is_unspecified()
                    && !ip.is_multicast()
                    && !matches!(ip, IpAddr::V4(v4) if v4.is_broadcast())
            })
    }
}

/// Parse one resolver as typed. `https://` addresses are DoH; everything else
/// is a plain `ip` or `ip:port`.
pub fn parse_dns_upstream(text: &str) -> Option<DnsUpstream> {
    let text = text.trim();
    match text.get(..8) {
        Some(scheme) if scheme.eq_ignore_ascii_case("https://") => {
            parse_doh(&text[8..]).map(DnsUpstream::Https)
        }
        _ => crate::dns::parse_resolver_addr(text).map(DnsUpstream::Plain),
    }
}

fn valid_doh_host(host: &str) -> bool {
    if host.parse::<Ipv4Addr>().is_ok() {
        return true;
    }
    // Allow at most one trailing FQDN dot; empty labels (`..` or bare `.`) fail below.
    let trimmed = host.strip_suffix('.').unwrap_or(host);
    if trimmed.is_empty() || trimmed.len() > 253 {
        return false;
    }
    let mut last_label = "";
    for label in trimmed.split('.') {
        if !(1..=63).contains(&label.len())
            || label.starts_with('-')
            || label.ends_with('-')
            || !label
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        {
            return false;
        }
        last_label = label;
    }
    // RFC 3696 / RFC 1123: reject all-numeric TLDs and malformed IPv4-like strings
    // such as `999.999.999.999` or `1.2.3`.
    !last_label.bytes().all(|b| b.is_ascii_digit())
}

fn parse_doh(rest: &str) -> Option<DohUrl> {
    if rest.len() > MAX_URL_BYTES
        || !rest.bytes().all(|b| b.is_ascii_graphic())
        || rest.contains(['#', '\\'])
    {
        return None;
    }
    let (authority, path) = match rest.find(['/', '?']) {
        Some(cut) => rest.split_at(cut),
        None => (rest, ""),
    };
    if authority.contains('@') {
        return None;
    }
    let (host, port) = if let Some(v6) = authority.strip_prefix('[') {
        let (host, tail) = v6.split_once(']')?;
        host.parse::<Ipv6Addr>().ok()?;
        (host, parse_port(tail)?)
    } else {
        let (host, tail) = match authority.find(':') {
            Some(cut) => authority.split_at(cut),
            None => (authority, ""),
        };
        if !valid_doh_host(host) {
            return None;
        }
        (host.strip_suffix('.').unwrap_or(host), parse_port(tail)?)
    };
    let path = match path {
        "" | "/" => "/dns-query".to_owned(),
        p if p.starts_with('?') => format!("/{p}"),
        p => p.to_owned(),
    };
    Some(DohUrl {
        host: host.to_ascii_lowercase(),
        port,
        path,
    })
}

/// The `:port` tail of an authority; nothing means 443.
fn parse_port(tail: &str) -> Option<u16> {
    if tail.is_empty() {
        return Some(443);
    }
    tail.strip_prefix(':')?.parse().ok().filter(|p| *p != 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doh(host: &str, port: u16, path: &str) -> Option<DnsUpstream> {
        Some(DnsUpstream::Https(DohUrl {
            host: host.into(),
            port,
            path: path.into(),
        }))
    }

    #[test]
    fn plain_and_doh_addresses_are_read() {
        assert_eq!(
            parse_dns_upstream(" 9.9.9.9 "),
            Some(DnsUpstream::Plain("9.9.9.9:53".parse().unwrap()))
        );
        assert_eq!(
            parse_dns_upstream("https://1.1.1.1/dns-query"),
            doh("1.1.1.1", 443, "/dns-query")
        );
        assert_eq!(
            parse_dns_upstream("HTTPS://Dns.Example"),
            doh("dns.example", 443, "/dns-query")
        );
        assert_eq!(
            parse_dns_upstream("https://dns.example./dns-query"),
            doh("dns.example", 443, "/dns-query")
        );
        assert_eq!(
            parse_dns_upstream("https://1dot1dot1dot1.cloudflare-dns.com/dns-query"),
            doh("1dot1dot1dot1.cloudflare-dns.com", 443, "/dns-query")
        );
        assert_eq!(
            parse_dns_upstream("https://xn--bcher-kva.example/dns-query"),
            doh("xn--bcher-kva.example", 443, "/dns-query")
        );
        assert_eq!(
            parse_dns_upstream("https://[2606:4700:4700::1111]:8443/q?x=1"),
            doh("2606:4700:4700::1111", 8443, "/q?x=1")
        );
        let DnsUpstream::Https(url) = parse_dns_upstream("https://[::1]:444/").unwrap() else {
            panic!("expected DoH");
        };
        assert_eq!(url.authority(), "[::1]:444");
        assert_eq!(url.ip(), Some("::1".parse().unwrap()));
    }

    #[test]
    fn malformed_addresses_are_refused() {
        for bad in [
            "",
            "dns.example",
            "http://1.1.1.1/dns-query",
            "tls://1.1.1.1",
            "https://",
            "https://user@dns.example/",
            "https://dns.example:0/",
            "https://dns.example:99999/",
            "https://[not-v6]/",
            "https://dns.example/a b",
            "https://dns.example/#x",
            "https://dns example/",
            "https://::1/",
            "https://999.999.999.999/dns-query",
            "https://1.2.3/dns-query",
            "https://1.2.3.4.5/dns-query",
            "https://01.02.03.04/dns-query",
            "https://12345/dns-query",
            "https://example.123/dns-query",
            "https://a..b/dns-query",
            "https://.a.b/dns-query",
            "https://a.b../dns-query",
            "https://./dns-query",
            "https://-a.example/dns-query",
            "https://a-.example/dns-query",
            "https://a_b.example/dns-query",
        ] {
            assert_eq!(parse_dns_upstream(bad), None, "{bad:?}");
        }
        let overlong_label = format!("https://{}.example/dns-query", "a".repeat(64));
        assert_eq!(parse_dns_upstream(&overlong_label), None);
        assert!(!parse_dns_upstream("https://0.0.0.0/").unwrap().is_usable());
        assert!(!parse_dns_upstream("224.0.0.1").unwrap().is_usable());
        assert!(parse_dns_upstream("https://dns.example/")
            .unwrap()
            .is_usable());
    }
}
