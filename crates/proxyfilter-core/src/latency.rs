//! The address every proxy node is timed against. One shared target keeps the
//! numbers comparable between nodes and protocols.

/// Used until the user chooses another address. Bing answers both from
/// mainland China and from abroad, so domestic and overseas nodes can both be
/// measured with it.
pub const DEFAULT_LATENCY_TEST_URL: &str = "https://www.bing.com";

/// Longest address accepted from the editor or a configuration file.
const MAX_URL: usize = 512;

/// A parsed test address: what to open a tunnel to and what to ask for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LatencyTarget {
    pub tls: bool,
    /// Host name or IP literal, without IPv6 brackets.
    pub host: String,
    pub port: u16,
    /// Path and query, always starting with `/`.
    pub path: String,
}

impl LatencyTarget {
    /// Accepts `http://` and `https://` addresses and a bare host such as
    /// `bing.com`, which means HTTPS. Credentials in the address are refused.
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        if text.is_empty() || text.len() > MAX_URL || !text.bytes().all(|b| b.is_ascii_graphic()) {
            return None;
        }
        let (tls, rest) = match text.split_once("://") {
            Some((scheme, rest)) if scheme.eq_ignore_ascii_case("https") => (true, rest),
            Some((scheme, rest)) if scheme.eq_ignore_ascii_case("http") => (false, rest),
            Some(_) => return None,
            None => (true, text),
        };
        // A fragment never goes on the wire.
        let rest = rest.split('#').next().unwrap_or_default();
        let end = rest.find(['/', '?']).unwrap_or(rest.len());
        let (authority, path) = rest.split_at(end);
        if authority.contains(['@', '\\']) {
            return None;
        }
        let (host, port) = match authority.strip_prefix('[') {
            Some(bracketed) => {
                let (host, after) = bracketed.split_once(']')?;
                host.parse::<std::net::Ipv6Addr>().ok()?;
                match after {
                    "" => (host, None),
                    _ => (host, Some(after.strip_prefix(':')?)),
                }
            }
            None => match authority.split_once(':') {
                Some((host, port)) => (host, Some(port)),
                None => (authority, None),
            },
        };
        let name_ok = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_' | b':');
        if host.is_empty() || host.len() > 253 || !host.bytes().all(name_ok) {
            return None;
        }
        let port = match port {
            Some(port) => port.parse::<u16>().ok().filter(|&p| p != 0)?,
            None if tls => 443,
            None => 80,
        };
        let path = match path.as_bytes().first() {
            None => "/".to_owned(),
            Some(b'/') => path.to_owned(),
            Some(_) => format!("/{path}"),
        };
        Some(Self {
            tls,
            host: host.to_owned(),
            port,
            path,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bare_host_means_https_and_paths_and_ports_are_kept() {
        let bare = LatencyTarget::parse(" bing.com ").unwrap();
        assert_eq!((bare.tls, bare.port, bare.path.as_str()), (true, 443, "/"));
        let full = LatencyTarget::parse("http://example.cn:8080/generate_204?a=1#top").unwrap();
        assert_eq!(full.host, "example.cn");
        assert_eq!(
            (full.tls, full.port, full.path.as_str()),
            (false, 8080, "/generate_204?a=1")
        );
        let v6 = LatencyTarget::parse("https://[::1]:8443").unwrap();
        assert_eq!((v6.host.as_str(), v6.port), ("::1", 8443));
        assert_eq!(LatencyTarget::parse("example.com?x").unwrap().path, "/?x");
        assert!(LatencyTarget::parse(DEFAULT_LATENCY_TEST_URL).is_some());
    }

    #[test]
    fn credentials_other_schemes_and_broken_addresses_are_refused() {
        for bad in [
            "",
            "ftp://example.com",
            "https://user:pass@example.com",
            "https://exa mple.com",
            "https://example.com:0",
            "https://example.com:99999",
            "https://",
            "https://[nope]",
            "example.com/\r\nHost: evil",
        ] {
            assert!(LatencyTarget::parse(bad).is_none(), "{bad:?}");
        }
    }
}
