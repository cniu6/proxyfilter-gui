//! Opaque adapter-id (GUID) encoding and saved-profile name validation.
//! Pure functions, unit-tested without touching the WLAN API.

use windows_sys::core::GUID;

/// Format a GUID as a stable lowercase string used as an opaque adapter id.
pub(super) fn guid_key(g: &GUID) -> String {
    format!(
        "{:08x}-{:04x}-{:04x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        g.data1,
        g.data2,
        g.data3,
        g.data4[0],
        g.data4[1],
        g.data4[2],
        g.data4[3],
        g.data4[4],
        g.data4[5],
        g.data4[6],
        g.data4[7]
    )
}

/// Parse a GUID previously emitted by [`guid_key`]; rejects anything else.
pub(super) fn parse_guid(id: &str) -> Option<GUID> {
    let parts: Vec<&str> = id.split('-').collect();
    if parts.len() != 5
        || parts[0].len() != 8
        || parts[1].len() != 4
        || parts[2].len() != 4
        || parts[3].len() != 4
        || parts[4].len() != 12
    {
        return None;
    }
    let d1 = u32::from_str_radix(parts[0], 16).ok()?;
    let d2 = u16::from_str_radix(parts[1], 16).ok()?;
    let d3 = u16::from_str_radix(parts[2], 16).ok()?;
    let tail: Vec<u8> = parts[3]
        .as_bytes()
        .chunks(2)
        .chain(parts[4].as_bytes().chunks(2))
        .map(|c| u8::from_str_radix(std::str::from_utf8(c).ok()?, 16).ok())
        .collect::<Option<Vec<_>>>()?;
    if tail.len() != 8 {
        return None;
    }
    Some(GUID {
        data1: d1,
        data2: d2,
        data3: d3,
        data4: tail.try_into().ok()?,
    })
}

/// Reject control characters and separators that could never be a profile name
/// we emitted; defence in depth against hostile persisted input.
pub(super) fn valid_profile_name(name: &str) -> bool {
    !name.is_empty()
        && name.chars().count() <= 256
        && !name
            .chars()
            .any(|c| c.is_control() || c == '\\' || c == '/' || c == ':')
}

#[cfg(test)]
mod tests {
    use super::{guid_key, parse_guid, valid_profile_name, GUID};

    #[test]
    fn guid_key_roundtrips() {
        let g = GUID {
            data1: 0x1234_5678,
            data2: 0x9abc,
            data3: 0xdef0,
            data4: [0x01, 0x23, 0x45, 0x67, 0x89, 0xab, 0xcd, 0xef],
        };
        let key = guid_key(&g);
        let back = parse_guid(&key).expect("parse");
        assert_eq!(back.data1, g.data1);
        assert_eq!(back.data2, g.data2);
        assert_eq!(back.data3, g.data3);
        assert_eq!(back.data4, g.data4);
        assert!(parse_guid("not-a-guid").is_none());
        assert!(parse_guid("../etc/passwd").is_none());
    }

    #[test]
    fn profile_name_rejects_separators() {
        assert!(valid_profile_name("Home-5G"));
        assert!(!valid_profile_name("a\\b"));
        assert!(!valid_profile_name("a:b"));
        assert!(!valid_profile_name("line\nbreak"));
    }
}
