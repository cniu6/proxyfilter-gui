//! Host-condition display data: pattern classification for chip coloring.
//! Classification is display-only — it never changes how a pattern is saved
//! or matched.
use std::net::IpAddr;
use std::str::FromStr;

/// Display-only classification of one host pattern; it never changes how the
/// pattern is saved or matched.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostKind {
    /// Bare domain or domain pattern without a wildcard marker.
    Domain,
    /// `.example.com` or `*.example.com` suffix match.
    Suffix,
    /// `*keyword*` style substring match.
    Keyword,
    /// A single literal IP address.
    Ip,
    /// Strict `a.b.c.d/n` CIDR.
    Cidr,
    /// `first-last` address range.
    Range,
    /// `192.168.*.*` style trailing wildcard.
    Wildcard,
}

/// Classify a stored domain/CIDR entry for chip coloring. Order matters:
/// suffix and CIDR markers win over generic wildcards.
pub fn classify_host(text: &str) -> HostKind {
    let t = text.trim();
    if t.contains('/') {
        return HostKind::Cidr;
    }
    if t.starts_with("*.") || t.starts_with('.') {
        return HostKind::Suffix;
    }
    if let Some((first, last)) = t.split_once('-') {
        if IpAddr::from_str(first).is_ok() && IpAddr::from_str(last).is_ok() {
            return HostKind::Range;
        }
    }
    let segments: Vec<&str> = t.split('.').collect();
    if segments.len() == 4
        && segments
            .iter()
            .all(|s| *s == "*" || s.bytes().all(|b| b.is_ascii_digit()) && !s.is_empty())
        && segments.contains(&"*")
    {
        return HostKind::Wildcard;
    }
    // `name.*` names one domain whatever its regional ending.
    let regional = t
        .strip_suffix(".*")
        .is_some_and(|name| !name.contains('*') && name.chars().any(char::is_alphabetic));
    if regional {
        return HostKind::Domain;
    }
    if t.contains('*') {
        return HostKind::Keyword;
    }
    if IpAddr::from_str(t).is_ok() {
        return HostKind::Ip;
    }
    HostKind::Domain
}

/// One domain pattern or CIDR entry shown as a chip.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostItem {
    pub text: String,
    pub kind: HostKind,
    /// Kept for callers that only need "came from the domains list".
    pub is_domain: bool,
}
