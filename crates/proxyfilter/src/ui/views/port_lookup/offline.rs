//! Pure offline IPv4/IPv6 CIDR and endpoint helpers. No network I/O, DNS,
//! config access or process data: every function works on user text only.
use ipnet::IpNet;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

impl CalcError {
    /// Stable numeric code for i18n rendering; no translated text is stored.
    pub(crate) fn code(self) -> u8 {
        match self {
            Self::Empty => 0,
            Self::Malformed => 1,
            Self::HostBitsSet => 2,
            Self::NotAnAddress => 3,
            Self::NotAnEndpoint => 4,
        }
    }
}

/// Structured CIDR result kept across renders and language changes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CidrInfo {
    pub input: String,
    pub family: &'static str,
    pub network: String,
    pub prefix: u8,
    pub netmask: String,
    pub wildcard: String,
    pub first: String,
    pub last: String,
    pub count: String,
    pub host_count: String,
}

/// A stable reason for a rejected offline calculation, rendered by i18n.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CalcError {
    Empty,
    Malformed,
    HostBitsSet,
    NotAnAddress,
    NotAnEndpoint,
}

fn pow2(exponent: u32) -> String {
    // 2^128 exceeds u128; decimal strings keep the full range exact.
    let mut digits = vec![1u8];
    for _ in 0..exponent {
        let mut carry = 0u16;
        for digit in &mut digits {
            let value = u16::from(*digit) * 2 + carry;
            *digit = (value % 10) as u8;
            carry = value / 10;
        }
        while carry > 0 {
            digits.push((carry % 10) as u8);
            carry /= 10;
        }
    }
    digits
        .into_iter()
        .rev()
        .map(|d| char::from(b'0' + d))
        .collect()
}

fn ipv4_mask(prefix: u8) -> u32 {
    if prefix == 0 {
        0
    } else {
        u32::MAX.checked_shl(u32::from(32 - prefix)).unwrap_or(0)
    }
}

/// Parse a strict IPv4/IPv6 CIDR. Host bits are rejected instead of silently
/// widening the user's range; bare addresses are treated as /32 or /128.
pub fn parse_cidr(raw: &str) -> Result<CidrInfo, CalcError> {
    let text = raw.trim();
    if text.is_empty() {
        return Err(CalcError::Empty);
    }
    let (addr, prefix, explicit) = match text.split_once('/') {
        Some((ip, prefix)) => (
            ip.parse::<IpAddr>().map_err(|_| CalcError::Malformed)?,
            prefix.parse::<u8>().map_err(|_| CalcError::Malformed)?,
            true,
        ),
        None => {
            let addr = text.parse::<IpAddr>().map_err(|_| CalcError::Malformed)?;
            let full = if addr.is_ipv4() { 32 } else { 128 };
            (addr, full, false)
        }
    };
    let max = if addr.is_ipv4() { 32 } else { 128 };
    if prefix > max {
        return Err(CalcError::Malformed);
    }
    let net = text
        .parse::<IpNet>()
        .or_else(|_| format!("{addr}/{prefix}").parse::<IpNet>())
        .map_err(|_| CalcError::Malformed)?;
    // Keep the original family while applying its prefix. In particular,
    // ::ffff:192.0.2.0/120 cannot be masked with IPv4 arithmetic.
    if explicit && net.network() != addr {
        return Err(CalcError::HostBitsSet);
    }
    let first = net.network();
    let last = net.broadcast();
    let (family, netmask, wildcard, count, host_count) = match net {
        IpNet::V4(_) => {
            let mask = ipv4_mask(prefix);
            (
                "IPv4",
                Ipv4Addr::from(mask).to_string(),
                Ipv4Addr::from(!mask).to_string(),
                (u128::from(1u32) << (32 - u32::from(prefix))).to_string(),
                if prefix >= 31 {
                    "0".to_owned()
                } else {
                    (u128::from(u32::MAX) >> u32::from(prefix))
                        .saturating_sub(1)
                        .to_string()
                },
            )
        }
        IpNet::V6(_) => (
            "IPv6",
            Ipv6Addr::from(u128::MAX.checked_shl(u32::from(128 - prefix)).unwrap_or(0)).to_string(),
            "—".to_owned(),
            pow2(128 - u32::from(prefix)),
            pow2(128 - u32::from(prefix)),
        ),
    };
    Ok(CidrInfo {
        input: text.to_owned(),
        family,
        network: first.to_string(),
        prefix,
        netmask,
        wildcard,
        first: first.to_string(),
        last: last.to_string(),
        count,
        host_count,
    })
}

/// Whether one address belongs to one CIDR; invalid input is never a match.
pub fn contains(cidr: &str, address: &str) -> bool {
    let Ok(addr) = address.trim().parse::<IpAddr>() else {
        return false;
    };
    let text = cidr.trim();
    match text.parse::<IpNet>() {
        Ok(net) if net.network() == net.addr() => {
            net.contains(&addr) || net.contains(&addr.to_canonical())
        }
        _ => text
            .parse::<IpAddr>()
            .is_ok_and(|one| one.to_canonical() == addr.to_canonical()),
    }
}

/// Normalize a bare address or `address:port` endpoint without DNS. Brackets
/// are required for IPv6 endpoints; a missing port leaves the address bare.
pub fn format_endpoint(raw: &str) -> Result<String, CalcError> {
    let text = raw.trim();
    if text.is_empty() {
        return Err(CalcError::Empty);
    }
    // An IPv6 endpoint without brackets is ambiguous with a bare address;
    // require brackets whenever a port is present.
    if let Ok(addr) = text.parse::<IpAddr>() {
        return Ok(addr.to_canonical().to_string());
    }
    let (host, port) = text.rsplit_once(':').ok_or(CalcError::NotAnEndpoint)?;
    let brackets = host.starts_with('[') && host.ends_with(']');
    let host = host
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(host);
    let addr = host
        .parse::<IpAddr>()
        .map_err(|_| CalcError::NotAnAddress)?;
    if addr.is_ipv6() != brackets {
        return Err(CalcError::NotAnEndpoint);
    }
    let port: u16 = port.parse().map_err(|_| CalcError::Malformed)?;
    if port == 0 {
        return Err(CalcError::Malformed);
    }
    Ok(match addr.to_canonical() {
        IpAddr::V4(v4) => format!("{v4}:{port}"),
        IpAddr::V6(v6) => format!("[{v6}]:{port}"),
    })
}

/// Normalize an address or endpoint inside arbitrary text. Non-address
/// tokens are left verbatim and returned with `false`; nothing is resolved.
pub fn convert_line(raw: &str) -> (String, bool) {
    let text = raw.trim();
    match format_endpoint(text) {
        Ok(normalized) => {
            let changed = normalized != text;
            (normalized, changed)
        }
        Err(_) => (text.to_owned(), false),
    }
}

pub(crate) mod render;

#[cfg(test)]
mod tests;
