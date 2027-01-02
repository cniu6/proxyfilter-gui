//! The v2ray protobuf files `dlc.dat` (GeoSiteList) and `geoip.dat`
//! (GeoIPList), read without a protobuf library: both are a list of entries,
//! each with a code and repeated items.

use super::set::{Builder, DestSet};
use std::net::IpAddr;

enum Value<'a> {
    Number(u64),
    Bytes(&'a [u8]),
}

fn varint(data: &mut &[u8]) -> Option<u64> {
    let mut out = 0u64;
    for shift in (0..64).step_by(7) {
        let (&byte, rest) = data.split_first()?;
        *data = rest;
        if shift == 63 && byte > 1 {
            return None;
        }
        out |= u64::from(byte & 0x7f) << shift;
        if byte < 0x80 {
            return Some(out);
        }
    }
    None
}

/// The next field as `(number, value)`; `None` at the end or on a broken file.
fn field<'a>(data: &mut &'a [u8]) -> Option<(u64, Value<'a>)> {
    if data.is_empty() {
        return None;
    }
    let tag = varint(data)?;
    let value = match tag & 7 {
        0 => Value::Number(varint(data)?),
        2 => {
            let len = usize::try_from(varint(data)?).ok()?;
            let (bytes, rest) = data.split_at_checked(len)?;
            *data = rest;
            Value::Bytes(bytes)
        }
        wire @ (1 | 5) => {
            let len = if wire == 1 { 8 } else { 4 };
            let (bytes, rest) = data.split_at_checked(len)?;
            *data = rest;
            Value::Bytes(bytes)
        }
        _ => return None,
    };
    Some((tag >> 3, value))
}

fn fields(mut data: &[u8]) -> impl Iterator<Item = (u64, Value<'_>)> {
    std::iter::from_fn(move || field(&mut data))
}

/// How many entries the file has, or `None` when it does not read to its end.
pub(super) fn entries(mut data: &[u8]) -> Option<usize> {
    let mut count = 0;
    while !data.is_empty() {
        match field(&mut data)? {
            (1, Value::Bytes(entry)) if code_of(entry).is_some() => count += 1,
            _ => return None,
        }
    }
    Some(count)
}

fn code_of(entry: &[u8]) -> Option<&str> {
    fields(entry).find_map(|f| match f {
        (1, Value::Bytes(code)) => std::str::from_utf8(code).ok(),
        _ => None,
    })
}

fn entry<'a>(data: &'a [u8], code: &str) -> Option<&'a [u8]> {
    fields(data).find_map(|f| match f {
        (1, Value::Bytes(entry))
            if code_of(entry).is_some_and(|c| c.eq_ignore_ascii_case(code)) =>
        {
            Some(entry)
        }
        _ => None,
    })
}

pub(super) fn geosite(data: &[u8], code: &str, attribute: Option<&str>) -> Option<DestSet> {
    let mut out = Builder::default();
    for f in fields(entry(data, code)?) {
        let (2, Value::Bytes(domain)) = f else {
            continue;
        };
        let mut kind = 0;
        let mut value = "";
        let mut valid_utf8 = true;
        let mut tagged = attribute.is_none();
        for f in fields(domain) {
            match f {
                (1, Value::Number(number)) => kind = number,
                (2, Value::Bytes(bytes)) => match std::str::from_utf8(bytes) {
                    Ok(text) => value = text,
                    Err(_) => valid_utf8 = false,
                },
                (3, Value::Bytes(tag)) => {
                    tagged |= attribute
                        .is_some_and(|a| code_of(tag).is_some_and(|k| k.eq_ignore_ascii_case(a)));
                }
                _ => {}
            }
        }
        if !valid_utf8 || !tagged || value.is_empty() {
            continue;
        }
        match kind {
            0 => out.keyword(value),
            1 => out.regex(value),
            2 => out.suffix(value),
            3 => out.full(value),
            _ => {}
        }
    }
    Some(out.build().0)
}

pub(super) fn geoip(data: &[u8], code: &str) -> Option<DestSet> {
    let found = entry(data, code)?;
    // A file may publish the complement of a list; rules cannot express that.
    if fields(found).any(|f| matches!(f, (3, Value::Number(1)))) {
        return None;
    }
    let mut out = Builder::default();
    for f in fields(found) {
        let (2, Value::Bytes(cidr)) = f else {
            continue;
        };
        let mut ip = None;
        let mut prefix = 0;
        for f in fields(cidr) {
            match f {
                (1, Value::Bytes(bytes)) => {
                    ip = <[u8; 4]>::try_from(bytes)
                        .map(IpAddr::from)
                        .or_else(|_| <[u8; 16]>::try_from(bytes).map(IpAddr::from))
                        .ok();
                }
                (2, Value::Number(number)) => prefix = u32::try_from(number).ok()?,
                _ => {}
            }
        }
        if !out.net(ip?, prefix) {
            return None;
        }
    }
    Some(out.build().0)
}
