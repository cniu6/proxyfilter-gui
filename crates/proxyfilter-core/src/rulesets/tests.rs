use super::*;
use std::net::IpAddr;

fn bytes(field: u8, value: &[u8]) -> Vec<u8> {
    assert!(value.len() < 128 * 128);
    let mut out = vec![field << 3 | 2];
    let mut len = value.len();
    while len >= 128 {
        out.push((len as u8 & 0x7f) | 0x80);
        len >>= 7;
    }
    out.push(len as u8);
    out.extend_from_slice(value);
    out
}

fn number(field: u8, value: u8) -> Vec<u8> {
    vec![field << 3, value]
}

fn domain(kind: u8, value: &str, attribute: Option<&str>) -> Vec<u8> {
    let mut out = number(1, kind);
    out.extend(bytes(2, value.as_bytes()));
    if let Some(attribute) = attribute {
        out.extend(bytes(3, &bytes(1, attribute.as_bytes())));
    }
    bytes(2, &out)
}

pub(crate) fn geosite_file() -> Vec<u8> {
    let mut entry = bytes(1, b"EXAMPLE");
    entry.extend(domain(2, "example.com", None));
    entry.extend(domain(3, "only.example.net", None));
    entry.extend(domain(0, "tracker", Some("ads")));
    entry.extend(domain(1, r"^cdn\d+\.example\.org$", None));
    bytes(1, &entry)
}

pub(crate) fn geoip_file() -> Vec<u8> {
    let cidr = |ip: &[u8], prefix: u8| {
        let mut out = bytes(1, ip);
        out.extend(number(2, prefix));
        bytes(2, &out)
    };
    let mut entry = bytes(1, b"ZZ");
    entry.extend(cidr(&[10, 0, 0, 0], 8));
    entry.extend(cidr(&[192, 0, 2, 0], 25));
    entry.extend(cidr(&[192, 0, 2, 128], 25));
    let mut six = [0; 16];
    six[0] = 0xfd;
    entry.extend(cidr(&six, 8));
    bytes(1, &entry)
}

fn ip(text: &str) -> IpAddr {
    text.parse().unwrap()
}

#[test]
fn terms_are_recognised() {
    assert_eq!(
        SetTerm::parse("GeoSite:google@ads"),
        Some(Some(SetTerm::GeoSite {
            code: "google",
            attribute: Some("ads")
        }))
    );
    assert_eq!(SetTerm::parse("geoip:cn"), Some(Some(SetTerm::GeoIp("cn"))));
    assert_eq!(
        SetTerm::parse("list:我的"),
        Some(Some(SetTerm::List("我的")))
    );
    assert_eq!(SetTerm::parse("geoip:"), Some(None));
    assert_eq!(SetTerm::parse("geosite:a b"), Some(None));
    // Addresses and names are not set terms.
    assert_eq!(SetTerm::parse("2001:db8::1"), None);
    assert_eq!(SetTerm::parse("example.com"), None);
}

#[test]
fn a_geosite_entry_reads_every_kind_and_filters_by_attribute() {
    let file = geosite_file();
    assert!(looks_like_dat(&file));
    assert!(!looks_like_dat(b"<html>not found</html>"));
    assert!(!looks_like_dat(&file[..file.len() - 1]));

    let all = dat::geosite(&file, "example", None).unwrap();
    for host in [
        "example.com",
        "www.example.com",
        "only.example.net",
        "a.tracker.io",
        "cdn12.example.org",
    ] {
        assert!(all.matches_host(host), "{host}");
    }
    for host in ["notexample.com", "www.only.example.net", "cdn.example.org"] {
        assert!(!all.matches_host(host), "{host}");
    }
    let ads = dat::geosite(&file, "Example", Some("ADS")).unwrap();
    assert_eq!(ads.len(), 1);
    assert!(ads.matches_host("tracker.io"));
    assert!(!ads.matches_host("example.com"));
    assert!(dat::geosite(&file, "missing", None).is_none());
}

#[test]
fn geoip_ranges_merge_and_match_both_families() {
    let set = dat::geoip(&geoip_file(), "zz").unwrap();
    assert_eq!(set.len(), 4);
    for hit in [
        "10.1.2.3",
        "192.0.2.1",
        "192.0.2.255",
        "fd00::1",
        "::ffff:10.0.0.1",
    ] {
        assert!(set.matches_ip(ip(hit)), "{hit}");
    }
    for miss in ["11.0.0.0", "9.255.255.255", "192.0.3.0", "fe00::1"] {
        assert!(!set.matches_ip(ip(miss)), "{miss}");
    }
}

#[test]
fn domain_list_attributes_are_not_part_of_the_name() {
    let parsed = list::parse("full:a.test:@cn\ndomain:b.test @ads @cn\nkeyword:zz @ads\n");
    assert_eq!(parsed.skipped, 0);
    for host in ["a.test", "x.b.test", "has-zz.test"] {
        assert!(parsed.set.matches_host(host), "{host}");
    }
}

#[test]
fn a_list_reads_clash_and_plain_forms() {
    let parsed = list::parse(
        "# comment\npayload:\n  - '+.suffix.test'\n  - exact.test\n  - 198.51.100.0/24\n\
         DOMAIN,full.test\nDOMAIN-SUFFIX,tail.test,Proxy\nDOMAIN-KEYWORD,word\n\
         IP-CIDR6,2001:db8::/32,no-resolve\nfull:v2.test\ndomain:v2tail.test\n\
         PROCESS-NAME,curl\nGEOIP,CN\nsingleword\n10.0.0.0/64\n",
    );
    assert_eq!(parsed.skipped, 4);
    let set = parsed.set;
    for host in [
        "suffix.test",
        "a.suffix.test",
        "exact.test",
        "full.test",
        "a.tail.test",
        "has-word.test",
        "v2.test",
        "a.v2tail.test",
    ] {
        assert!(set.matches_host(host), "{host}");
    }
    assert!(!set.matches_host("a.exact.test"));
    assert!(!set.matches_host("a.full.test"));
    assert!(set.matches_ip(ip("198.51.100.9")));
    assert!(set.matches_ip(ip("2001:db8::9")));
    assert!(!set.matches_ip(ip("198.51.101.9")));
}

/// The only test that installs data: the registry is shared by the process.
#[test]
fn rules_match_through_downloaded_sets() {
    use crate::rules::{CompiledRuleSnapshot, FlowQuery};
    use crate::{RoutingRule, RuleAction, TransportProtocol};

    let rule = |id: &str, domains: &[&str], cidrs: &[&str]| -> RoutingRule {
        serde_json::from_value(serde_json::json!({
            "id": id, "name": id, "enabled": true, "priority": 1,
            "processes": [], "domains": domains, "cidrs": cidrs, "ports": [],
            "protocol": "Any", "action": "Block",
        }))
        .unwrap()
    };
    let rules = vec![
        rule("site", &["geosite:example@ads"], &[]),
        rule("ip", &[], &["geoip:zz"]),
        rule("list", &["list:mine"], &[]),
        rule("gone", &["geosite:missing"], &[]),
        rule("unread", &[], &["geoip:xx"]),
    ];
    crate::rules::validate_rules(&rules, &[], &RuleAction::Direct).unwrap();
    let hit = |snapshot: &CompiledRuleSnapshot, host: Option<&str>, ip: Option<&str>| {
        snapshot
            .evaluate(&FlowQuery {
                process_name: "curl",
                process_path: "",
                dst_domain: host,
                dst_ip: ip.map(|ip| ip.parse().unwrap()),
                dst_port: 443,
                protocol: TransportProtocol::Tcp,
            })
            .rule_id
    };
    let compile = || CompiledRuleSnapshot::compile(1, rules.clone(), vec![], RuleAction::Direct);
    let before = compile();

    let dir = tempfile::tempdir().unwrap();
    let file = |name: &str, bytes: &[u8]| {
        let path = dir.path().join(name);
        std::fs::write(&path, bytes).unwrap();
        path
    };
    install(RuleDataFiles {
        geosite: Some(file("geosite.dat", &geosite_file())),
        geoip: Some(file("geoip.dat", &geoip_file())),
        lists: vec![(
            "Mine".into(),
            file("mine.txt", b"DOMAIN-SUFFIX,listed.test\n203.0.113.0/24\n"),
        )],
        ..Default::default()
    });
    let after = compile();
    assert!(any_missing(&rules));
    assert!(!any_missing(&rules[..3]));
    assert_eq!(hit(&after, Some("a.tracker.io"), None), "site");
    assert_eq!(hit(&after, None, Some("10.9.9.9")), "ip");
    assert_eq!(hit(&after, Some("www.listed.test"), None), "list");
    assert_eq!(hit(&after, None, Some("203.0.113.7")), "list");
    // Nothing else, including the rules whose data is missing.
    for (host, ip) in [
        (Some("example.com"), None),
        (Some("other.test"), Some("198.18.0.1")),
        (None, None),
    ] {
        let id = hit(&after, host, ip);
        assert!(
            !["site", "ip", "list", "gone", "unread"].contains(&id.as_str()),
            "{host:?} {ip:?} matched {id}"
        );
    }
    // A connection that only has a name meets `geoip:` once it was looked up,
    // and written prefixes never do.
    let name = "looked-up.test";
    let query = FlowQuery {
        process_name: "curl",
        process_path: "",
        dst_domain: Some(name),
        dst_ip: None,
        dst_port: 443,
        protocol: TransportProtocol::Tcp,
    };
    assert!(after.uses_address_sets() && after.wants_address(&query));
    assert_ne!(hit(&after, Some(name), None), "ip");
    super::resolved::remember(name, &["10.9.9.9".parse().unwrap()]);
    assert!(!after.wants_address(&query));
    assert_eq!(hit(&after, Some(name), None), "ip");
    // Rules compiled before the data arrived stay as they were, and are known
    // to be stale.
    assert_ne!(hit(&before, Some("a.tracker.io"), None), "site");
    install(RuleDataFiles::default());
    assert_ne!(hit(&compile(), None, Some("10.9.9.9")), "ip");
}

/// Against the published files: `PROXYFILTER_RULE_DATA=<dir> cargo test -- --ignored`.
#[test]
#[ignore = "needs the downloaded dlc.dat and geoip.dat"]
fn the_published_files_read() {
    let dir = std::path::PathBuf::from(std::env::var("PROXYFILTER_RULE_DATA").unwrap());
    let site = std::fs::read(dir.join("dlc.dat")).unwrap();
    let ips = std::fs::read(dir.join("geoip.dat")).unwrap();
    assert!(looks_like_dat(&site) && looks_like_dat(&ips));
    for (code, host) in [
        ("cn", "www.baidu.com"),
        ("google", "www.google.com"),
        ("geolocation-!cn", "github.com"),
        ("private", "localhost"),
    ] {
        let started = std::time::Instant::now();
        let set = dat::geosite(&site, code, None).unwrap();
        eprintln!("geosite:{code} {} in {:?}", set.len(), started.elapsed());
        assert!(set.matches_host(host), "{code} {host}");
        assert!(!set.matches_host("not-listed.invalid-example"), "{code}");
    }
    for (code, hit, miss) in [
        ("cn", "114.114.114.114", "8.8.8.8"),
        ("private", "192.168.1.1", "8.8.8.8"),
        ("us", "8.8.8.8", "114.114.114.114"),
    ] {
        let started = std::time::Instant::now();
        let set = dat::geoip(&ips, code).unwrap();
        eprintln!("geoip:{code} {} in {:?}", set.len(), started.elapsed());
        assert!(set.matches_ip(ip(hit)), "{code} {hit}");
        assert!(!set.matches_ip(ip(miss)), "{code} {miss}");
    }
}
