//! Subscribed rule lists: Clash rule providers (the `payload:` form) and plain
//! text lists, one entry a line.

use super::set::{Builder, DestSet};
use std::net::IpAddr;

pub(super) struct Parsed {
    pub set: DestSet,
    /// Lines of a kind that a destination set cannot express, such as a
    /// process name or a port.
    pub skipped: usize,
}

pub(super) fn parse(text: &str) -> Parsed {
    let mut out = Builder::default();
    let mut skipped = 0;
    for line in text.trim_start_matches('\u{feff}').lines() {
        let line = line.trim();
        if line.is_empty()
            || line == "payload:"
            || ["#", "//", ";", "!"].iter().any(|c| line.starts_with(c))
        {
            continue;
        }
        // A YAML list item, quoted or not, possibly with a trailing comment.
        let line = line.strip_prefix("- ").unwrap_or(line).trim();
        let unquoted = line.trim_matches(|c| c == '\'' || c == '"');
        let is_regex = unquoted
            .split_once(',')
            .is_some_and(|(kind, _)| kind.trim().eq_ignore_ascii_case("DOMAIN-REGEX"));
        let line = if is_regex {
            unquoted
        } else {
            line.split(" #")
                .next()
                .unwrap_or(line)
                .trim()
                .trim_matches(|c| c == '\'' || c == '"')
        };
        if !entry(&mut out, line) {
            skipped += 1;
        }
    }
    let (set, unusable) = out.build();
    Parsed {
        set,
        skipped: skipped + unusable,
    }
}

fn domain(value: &str) -> Option<&str> {
    let value = value.strip_suffix('.').unwrap_or(value);
    (!value.is_empty()
        && value.len() <= 253
        && value.split('.').all(|label| {
            !label.is_empty()
                && label
                    .chars()
                    .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_'))
        }))
    .then_some(value)
}

fn net(out: &mut Builder, value: &str) -> bool {
    let (ip, prefix) = match value.split_once('/') {
        Some((ip, prefix)) => (ip, prefix.parse::<u32>().ok()),
        None => (value, None),
    };
    let Ok(ip) = ip.parse::<IpAddr>() else {
        return false;
    };
    match prefix {
        Some(prefix) => out.net(ip, prefix),
        None if value.contains('/') => false,
        None => out.net(ip, if ip.is_ipv4() { 32 } else { 128 }),
    }
}

/// Add one entry; `false` when it cannot be used.
fn entry(out: &mut Builder, line: &str) -> bool {
    if let Some((kind, rest)) = line.split_once(',') {
        // `TYPE,value[,options]`; the policy name some lists add is ignored.
        let value = rest.split(',').next().unwrap_or_default().trim();
        return match kind.trim().to_ascii_uppercase().as_str() {
            "DOMAIN" => domain(value).map(|v| out.full(v)).is_some(),
            "DOMAIN-SUFFIX" => domain(value).map(|v| out.suffix(v)).is_some(),
            "DOMAIN-KEYWORD" if !value.is_empty() => {
                out.keyword(value);
                true
            }
            "DOMAIN-REGEX" if !rest.trim().is_empty() => {
                // The expression itself may hold commas, so only strip known trailing options.
                let mut pattern = rest.trim();
                while let Some((head, tail)) = pattern.rsplit_once(',') {
                    if matches!(
                        tail.trim().to_ascii_lowercase().as_str(),
                        "no-resolve" | "direct" | "proxy" | "reject"
                    ) {
                        pattern = head.trim();
                    } else {
                        break;
                    }
                }
                if pattern.is_empty() {
                    return false;
                }
                out.regex(pattern);
                true
            }
            "IP-CIDR" | "IP-CIDR6" => net(out, value),
            _ => false,
        };
    }
    if let Some((kind, value)) = line.split_once(':') {
        // The domain-list text form (`kind:value[@attr]`).
        let kind = kind.trim().to_ascii_lowercase();
        let value = value.split(" @").next().unwrap_or(value).trim();
        let value = if kind == "regexp" {
            value
        } else {
            value.split('@').next().unwrap_or(value).trim()
        };
        match kind.as_str() {
            "full" => return domain(value).map(|v| out.full(v)).is_some(),
            "domain" => return domain(value).map(|v| out.suffix(v)).is_some(),
            "keyword" if !value.is_empty() => {
                out.keyword(value);
                return true;
            }
            "regexp" if !value.is_empty() => {
                out.regex(value);
                return true;
            }
            _ => {}
        }
    }
    if net(out, line) {
        return true;
    }
    // Clash domain providers: `+.a.com` and `.a.com` cover subdomains, `*.a.com`
    // is read the same way, and a bare name means that name only.
    if let Some(name) = ["+.", "*.", "."].iter().find_map(|p| line.strip_prefix(p)) {
        return domain(name).map(|v| out.suffix(v)).is_some();
    }
    // A single word is more likely a stray keyword than a host.
    domain(line)
        .filter(|v| v.contains('.'))
        .map(|v| out.full(v))
        .is_some()
}
