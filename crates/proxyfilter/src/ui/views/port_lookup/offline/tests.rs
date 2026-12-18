//! Behavior tests for offline CIDR and endpoint calculations.
use super::{contains, convert_line, format_endpoint, parse_cidr, CalcError};

#[test]
fn ipv4_cidr_calculates_ranges_without_rounding_host_bits() {
    let info = parse_cidr("192.0.2.128/25").unwrap();
    assert_eq!(info.family, "IPv4");
    assert_eq!(info.network, "192.0.2.128");
    assert_eq!(info.netmask, "255.255.255.128");
    assert_eq!(info.wildcard, "0.0.0.127");
    assert_eq!(info.first, "192.0.2.128");
    assert_eq!(info.last, "192.0.2.255");
    assert_eq!(info.count, "128");
    assert_eq!(info.host_count, "126");
    assert_eq!(parse_cidr("192.0.2.7/32").unwrap().host_count, "0");
    assert_eq!(parse_cidr("0.0.0.0/0").unwrap().count, "4294967296");
}

#[test]
fn mapped_cidr_preserves_the_prefix_family_and_bare_membership_is_exact() {
    assert_eq!(parse_cidr("::ffff:192.0.2.0/120").unwrap().count, "256");
    assert_eq!(
        parse_cidr("::ffff:192.0.2.1/120"),
        Err(CalcError::HostBitsSet)
    );
    assert!(contains("::ffff:192.0.2.0/120", "::ffff:192.0.2.1"));
    assert!(contains("::1", "::1"));
    assert!(!contains("::1", "::2"));
    assert_eq!(convert_line("2001:0DB8::1"), ("2001:db8::1".into(), true));
    assert!(format_endpoint("2001:db8::1:65535").is_err());
}

#[test]
fn ipv6_cidr_uses_full_precision_and_canonical_form() {
    let info = parse_cidr("2001:db8::/126").unwrap();
    assert_eq!(info.family, "IPv6");
    assert_eq!(info.first, "2001:db8::");
    assert_eq!(info.last, "2001:db8::3");
    assert_eq!(info.prefix, 126);
    assert_eq!(info.count, "4");
    assert_eq!(info.host_count, "4");
    assert_eq!(parse_cidr("::1").unwrap().prefix, 128);
    assert_eq!(
        parse_cidr("::/0").unwrap().count,
        "340282366920938463463374607431768211456"
    );
}

#[test]
fn cidr_rejects_empty_out_of_range_and_nonzero_host_bits() {
    assert_eq!(parse_cidr("  "), Err(CalcError::Empty));
    assert_eq!(parse_cidr("192.0.2.1/33"), Err(CalcError::Malformed));
    assert_eq!(parse_cidr("2001:db8::/129"), Err(CalcError::Malformed));
    assert_eq!(parse_cidr("example.org/24"), Err(CalcError::Malformed));
    assert_eq!(parse_cidr("192.0.2.7/24"), Err(CalcError::HostBitsSet));
    assert!(contains("192.0.2.0/24", "192.0.2.44"));
    assert!(!contains("192.0.2.0/24", "192.0.3.44"));
    assert!(!contains("not a cidr", "192.0.2.44"));
    assert!(contains("2001:db8::/32", "2001:db8:ffff::1"));
}

#[test]
fn endpoint_conversion_is_offline_and_ipv6_aware() {
    assert_eq!(
        format_endpoint(" 127.0.0.1:8080 ").unwrap(),
        "127.0.0.1:8080"
    );
    assert_eq!(format_endpoint("[::1]:443").unwrap(), "[::1]:443");
    assert_eq!(format_endpoint("::1").unwrap(), "::1");
    assert_eq!(
        format_endpoint("[::ffff:127.0.0.1]:80").unwrap(),
        "127.0.0.1:80"
    );
    assert_eq!(format_endpoint("127.0.0.1:0"), Err(CalcError::Malformed));
    assert_eq!(
        format_endpoint("localhost:80"),
        Err(CalcError::NotAnAddress)
    );
    assert_eq!(format_endpoint("::1:443"), Ok("::1:443".to_owned()));
    assert_eq!(format_endpoint(""), Err(CalcError::Empty));
}

#[test]
fn convert_line_preserves_unrecognized_text_and_reports_conversion() {
    assert_eq!(convert_line(" 192.0.2.1 "), ("192.0.2.1".into(), false));
    assert_eq!(
        convert_line("[2001:DB8::1]:443"),
        ("[2001:db8::1]:443".into(), true)
    );
    assert_eq!(convert_line("ProxyFilter"), ("ProxyFilter".into(), false));
}
