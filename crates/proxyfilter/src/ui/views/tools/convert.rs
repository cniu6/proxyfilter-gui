//! Pure text helper for the quick tools. No network, clock or window access.
use std::net::IpAddr;

fn valid_name(host: &str) -> bool {
    host.len() <= 253
        && host.trim_end_matches('.').split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && label
                    .chars()
                    .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_'))
        })
}

/// Split pasted text into a host and an optional port. Accepts a bare name or
/// address, `host:port`, `[v6]:port`, and a URL, whose scheme then supplies the
/// port. Returns `None` for anything a lookup could not use.
pub(super) fn target(raw: &str) -> Option<(String, Option<u16>)> {
    let text = raw.trim();
    let (rest, implied) = match text.split_once("://") {
        Some((scheme, rest)) => (
            rest,
            match scheme.to_ascii_lowercase().as_str() {
                "http" | "ws" => Some(80),
                "https" | "wss" => Some(443),
                _ => None,
            },
        ),
        None => (text, None),
    };
    let authority = rest.split(['/', '?', '#']).next()?;
    let authority = authority.rsplit('@').next()?;
    if let Ok(ip) = authority.parse::<IpAddr>() {
        return Some((ip.to_string(), implied));
    }
    let port = |text: &str| text.parse::<u16>().ok().filter(|p| *p > 0);
    if let Some(inner) = authority.strip_prefix('[') {
        let (host, tail) = inner.split_once(']')?;
        let ip = host.parse::<IpAddr>().ok()?;
        let explicit = match tail.strip_prefix(':') {
            Some(text) => Some(port(text)?),
            None if tail.is_empty() => implied,
            None => return None,
        };
        return Some((ip.to_string(), explicit));
    }
    let (host, explicit) = match authority.split_once(':') {
        Some((host, text)) => (host, Some(port(text)?)),
        None => (authority, implied),
    };
    valid_name(host).then(|| (host.to_owned(), explicit))
}

#[cfg(test)]
mod tests;
