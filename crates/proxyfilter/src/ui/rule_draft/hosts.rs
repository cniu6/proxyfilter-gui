//! The merged host field splits into `domains`/`cidrs` on save. Address-shaped
//! tokens that cannot parse as IP/CIDR/range/wildcard are rejected instead of
//! silently becoming never-matching domains (the `1.2.3` trap).
use super::terms::{quote_term, split_terms, TermError};
use proxyfilter_core::rulesets::SetTerm;

/// Which stored list a token belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostTarget {
    Domain,
    Address,
}

/// Typed input failure; display text is resolved from the catalog at render.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostError {
    Terms(TermError),
    NumericDotted,
}

impl HostError {
    /// Localized, catalog-backed reason for chip call sites.
    pub fn text(self) -> String {
        self.cause().text()
    }

    pub(in crate::ui) fn cause(self) -> super::validation::Cause {
        use super::validation::Cause;
        match self {
            Self::Terms(error) => error.cause(),
            Self::NumericDotted => Cause::Local(crate::i18n::rule_editor::reason_numeric_host),
        }
    }
}

/// One classified token for the chips preview; `invalid` carries a typed
/// cause so every chip can render in the current language.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostToken {
    pub text: String,
    pub target: HostTarget,
    pub invalid: Option<HostError>,
}

/// Characters that can appear in an address selector: digits, hex letters
/// and the separators IP/CIDR/range/wildcard forms use. Anything else (a
/// `g`-`z` letter, `_`, unicode) makes the token a domain candidate.
fn address_shaped(token: &str) -> bool {
    !token.is_empty()
        && token
            .chars()
            .all(|ch| ch.is_ascii_digit() || ch.is_ascii_hexdigit() || ":.*-/".contains(ch))
}

/// Only digits and dots, with at least one dot: `1.2.3`, `10.0.0.256`.
fn numeric_dotted(token: &str) -> bool {
    token.contains('.') && token.chars().all(|ch| ch.is_ascii_digit() || ch == '.')
}

/// Mirror of the core's address forms closely enough to route tokens: CIDR,
/// `a-b` IP range, trailing-octet IPv4 wildcard or a plain IP literal.
fn parses_as_address(token: &str) -> bool {
    use std::net::IpAddr;
    if token.contains('/') {
        let Some((addr, prefix)) = token.split_once('/') else {
            return false;
        };
        return !prefix.is_empty()
            && prefix.chars().all(|ch| ch.is_ascii_digit())
            && addr.parse::<IpAddr>().is_ok();
    }
    if token.contains('-') {
        let Some((start, end)) = token.split_once('-') else {
            return false;
        };
        return start.parse::<IpAddr>().is_ok() && end.parse::<IpAddr>().is_ok();
    }
    if token.contains('*') {
        let parts: Vec<&str> = token.split('.').collect();
        return parts.len() == 4
            && parts.contains(&"*")
            && parts.iter().all(|part| {
                *part == "*"
                    || (part.chars().all(|ch| ch.is_ascii_digit())
                        && part.parse::<u16>().is_ok_and(|v| v <= 255))
            });
    }
    token.parse::<IpAddr>().is_ok()
}

/// Route one host token. Address-shaped input that fails every address form
/// falls back to the domain parser — except pure digit-dot text, which is
/// almost certainly a mistyped IP and must surface as an error.
pub(super) fn classify_token(token: &str) -> HostToken {
    let invalid = if address_shaped(token) && !parses_as_address(token) && numeric_dotted(token) {
        Some(HostError::NumericDotted)
    } else {
        None
    };
    // `geoip:` names addresses; `geosite:` and `list:` are read with the names.
    let address_set = matches!(SetTerm::parse(token), Some(Some(SetTerm::GeoIp(_))));
    let target = if invalid.is_some() {
        HostTarget::Domain
    } else if address_set || (address_shaped(token) && parses_as_address(token)) {
        HostTarget::Address
    } else {
        HostTarget::Domain
    };
    HostToken {
        text: token.to_owned(),
        target,
        invalid,
    }
}

/// Split merged host text into `(domains, cidrs)` preserving order inside
/// each list. Rejects empty terms, unclosed quotes and numeric-dotted traps.
pub(super) fn split_hosts(raw: &str) -> Result<(Vec<String>, Vec<String>), HostError> {
    let mut domains = Vec::new();
    let mut cidrs = Vec::new();
    for term in split_terms(raw).map_err(HostError::Terms)? {
        let token = classify_token(&term);
        if let Some(reason) = token.invalid {
            return Err(reason);
        }
        match token.target {
            HostTarget::Domain => domains.push(term),
            HostTarget::Address => cidrs.push(term),
        }
    }
    Ok((domains, cidrs))
}

/// Canonical merged text for the field; domains come first, then addresses.
pub(super) fn merge_hosts(domains: &[String], cidrs: &[String]) -> String {
    domains
        .iter()
        .chain(cidrs.iter())
        .map(|term| quote_term(term))
        .collect::<Vec<_>>()
        .join("; ")
}

/// Chips preview: every token classified, invalid ones marked but kept so
/// the UI can show all problems at once.
pub fn preview(raw: &str) -> Result<Vec<HostToken>, TermError> {
    Ok(split_terms(raw)?
        .iter()
        .map(|term| classify_token(term))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::{classify_token, merge_hosts, preview, split_hosts, HostError, HostTarget};

    fn split(raw: &str) -> (Vec<String>, Vec<String>) {
        split_hosts(raw).unwrap()
    }

    #[test]
    fn address_forms_route_to_cidrs() {
        let (domains, cidrs) = split(
            "192.168.1.1; 10.0.0.0/8; 10.1.0.0-10.5.255.255; 192.168.*.*; ::1; fe80::/10; 2001:db8::1-2001:db8::ff",
        );
        assert!(domains.is_empty());
        assert_eq!(
            cidrs,
            [
                "192.168.1.1",
                "10.0.0.0/8",
                "10.1.0.0-10.5.255.255",
                "192.168.*.*",
                "::1",
                "fe80::/10",
                "2001:db8::1-2001:db8::ff"
            ]
        );
    }

    #[test]
    fn sets_go_to_the_list_they_are_matched_in() {
        let (domains, cidrs) = split("geosite:cn; geoip:cn; list:mine; GeoIP:private");
        assert_eq!(domains, ["geosite:cn", "list:mine"]);
        assert_eq!(cidrs, ["geoip:cn", "GeoIP:private"]);
    }

    #[test]
    fn domain_forms_route_to_domains() {
        let (domains, cidrs) = split("example.com; *.example.org; .cdn.test; *tracker*; dead.beef");
        assert_eq!(
            domains,
            [
                "example.com",
                "*.example.org",
                ".cdn.test",
                "*tracker*",
                "dead.beef"
            ]
        );
        assert!(cidrs.is_empty());
    }

    #[test]
    fn numeric_dotted_is_invalid_not_a_domain() {
        for raw in ["1.2.3", "10.0.0.256", "1.2.3.4.5"] {
            let error = split_hosts(raw).unwrap_err();
            assert_eq!(error, HostError::NumericDotted);
        }
        // Address-shaped but not numeric-dotted falls through to the domain
        // parser, which rejects it later with its own message.
        assert_eq!(classify_token(":::").target, HostTarget::Domain);
        assert!(classify_token(":::").invalid.is_none());
    }

    #[test]
    fn order_is_kept_within_each_list_and_quotes_survive() {
        let (domains, cidrs) = split("b.com; 10.0.0.1; a.com; 192.168.0.0/16");
        assert_eq!(domains, ["b.com", "a.com"]);
        assert_eq!(cidrs, ["10.0.0.1", "192.168.0.0/16"]);
        let (domains, _) = split("\"quoted name.example\"");
        assert_eq!(domains, ["quoted name.example"]);
    }

    #[test]
    fn merge_then_split_round_trips_for_valid_stored_lists() {
        let domains = vec!["a.com".to_owned(), "*.b.org".to_owned()];
        let cidrs = vec!["10.0.0.0/8".to_owned(), "::1".to_owned()];
        let merged = merge_hosts(&domains, &cidrs);
        assert_eq!(merged, "a.com; *.b.org; 10.0.0.0/8; ::1");
        assert_eq!(split(&merged), (domains, cidrs));
    }

    #[test]
    fn preview_marks_invalid_without_failing() {
        let tokens = preview("ok.com; 1.2.3; 10.0.0.1").unwrap();
        assert_eq!(tokens.len(), 3);
        assert!(tokens[0].invalid.is_none() && tokens[2].invalid.is_none());
        assert!(tokens[1].invalid.is_some());
        assert!(preview("\"open").is_err());
    }
}
