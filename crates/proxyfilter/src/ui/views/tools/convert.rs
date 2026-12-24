//! Pure text helpers for the quick tools. No network, clock or window access:
//! callers pass "now" and random bytes in, so every branch is testable.
use base64::engine::general_purpose::{STANDARD, STANDARD_NO_PAD, URL_SAFE, URL_SAFE_NO_PAD};
use base64::Engine;
use chrono::{DateTime, Local, NaiveDate, NaiveDateTime, SecondsFormat, TimeZone, Utc};
use percent_encoding::{percent_decode_str, utf8_percent_encode, AsciiSet, NON_ALPHANUMERIC};
use std::net::IpAddr;

/// RFC 3986 unreserved characters stay as they are; everything else is escaped.
const URL_ESCAPES: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'.')
    .remove(b'_')
    .remove(b'~');

/// Letters and digits without the look-alikes 0 O 1 l I, so a password can be
/// read out loud and needs no escaping inside a proxy URL.
const PASSWORD_CHARS: &[u8] = b"23456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz";

/// Unix values at or above this are milliseconds; as seconds they would lie
/// past the year 5000.
const MILLIS_FROM: u64 = 100_000_000_000;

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

pub(super) fn base64_encode(text: &str) -> String {
    STANDARD.encode(text)
}

/// Standard or URL-safe alphabet, padded or not. `None` when the text is not
/// Base64 or the bytes are not readable text.
pub(super) fn base64_decode(text: &str) -> Option<String> {
    let bytes = [STANDARD, STANDARD_NO_PAD, URL_SAFE, URL_SAFE_NO_PAD]
        .iter()
        .find_map(|engine| engine.decode(text).ok())?;
    String::from_utf8(bytes).ok()
}

pub(super) fn url_encode(text: &str) -> String {
    utf8_percent_encode(text, URL_ESCAPES).to_string()
}

pub(super) fn url_decode(text: &str) -> Option<String> {
    percent_decode_str(text)
        .decode_utf8()
        .ok()
        .map(|decoded| decoded.into_owned())
}

/// Read a Unix time in seconds or milliseconds, an RFC 3339 time, or a plain
/// date and time in this machine's zone.
pub(super) fn instant(raw: &str) -> Option<DateTime<Utc>> {
    let text = raw.trim();
    if let Ok(value) = text.parse::<i64>() {
        return if value.unsigned_abs() >= MILLIS_FROM {
            DateTime::from_timestamp_millis(value)
        } else {
            DateTime::from_timestamp(value, 0)
        };
    }
    if let Ok(time) = DateTime::parse_from_rfc3339(text) {
        return Some(time.with_timezone(&Utc));
    }
    let naive = ["%Y-%m-%d %H:%M:%S", "%Y-%m-%dT%H:%M:%S", "%Y-%m-%d %H:%M"]
        .iter()
        .find_map(|format| NaiveDateTime::parse_from_str(text, format).ok())
        .or_else(|| {
            NaiveDate::parse_from_str(text, "%Y-%m-%d")
                .ok()?
                .and_hms_opt(0, 0, 0)
        })?;
    // A clock change can skip or repeat an hour; the earlier reading is used.
    Local
        .from_local_datetime(&naive)
        .earliest()
        .map(|time| time.with_timezone(&Utc))
}

pub(super) fn local_text(time: DateTime<Utc>) -> String {
    time.with_timezone(&Local)
        .format("%Y-%m-%d %H:%M:%S %:z")
        .to_string()
}

pub(super) fn utc_text(time: DateTime<Utc>) -> String {
    time.to_rfc3339_opts(SecondsFormat::Secs, true)
}

/// One link speed in the units providers, browsers and systems show.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Speed {
    bytes: f64,
}

impl Speed {
    /// `value` is megabits or, with `bytes`, megabytes per second.
    pub(super) fn parse(value: &str, bytes: bool) -> Option<Self> {
        let value: f64 = value.trim().parse().ok()?;
        (value.is_finite() && value > 0. && value <= 1e9).then_some(Self {
            bytes: value * if bytes { 1e6 } else { 1e6 / 8. },
        })
    }

    pub(super) fn megabits(self) -> String {
        short(self.bytes * 8. / 1e6)
    }

    pub(super) fn megabytes(self) -> String {
        short(self.bytes / 1e6)
    }

    pub(super) fn mebibytes(self) -> String {
        short(self.bytes / f64::from(1 << 20))
    }

    /// Whole seconds to move `gigabytes` at full speed, never less than one.
    pub(super) fn seconds_for(self, gigabytes: f64) -> u64 {
        (gigabytes * 1e9 / self.bytes).ceil().max(1.) as u64
    }
}

/// Up to two decimals, without trailing zeros.
fn short(value: f64) -> String {
    let text = format!("{value:.2}");
    text.trim_end_matches('0').trim_end_matches('.').to_owned()
}

/// Map random bytes to password characters. Bytes past the last full multiple
/// of the alphabet are skipped, so every character is equally likely.
pub(super) fn password(length: usize, mut fill: impl FnMut(&mut [u8]) -> bool) -> Option<String> {
    let limit = 256 - 256 % PASSWORD_CHARS.len();
    let mut out = String::with_capacity(length);
    let mut bytes = [0_u8; 64];
    while out.len() < length {
        if !fill(&mut bytes) {
            return None;
        }
        out.extend(
            bytes
                .iter()
                .map(|byte| usize::from(*byte))
                .filter(|byte| *byte < limit)
                .take(length - out.len())
                .map(|byte| char::from(PASSWORD_CHARS[byte % PASSWORD_CHARS.len()])),
        );
    }
    Some(out)
}

/// A version 4 UUID from 16 random bytes.
pub(super) fn uuid(mut bytes: [u8; 16]) -> String {
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let mut out = String::with_capacity(36);
    for (index, byte) in bytes.iter().enumerate() {
        if matches!(index, 4 | 6 | 8 | 10) {
            out.push('-');
        }
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

#[cfg(test)]
mod tests;
