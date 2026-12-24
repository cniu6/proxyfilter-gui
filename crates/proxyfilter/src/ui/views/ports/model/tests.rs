use super::{needs_nonloopback_confirmation, Pending, RouteChoice};
use proxyfilter_core::{AppConfig, ProxyPort};

fn port(id: &str) -> ProxyPort {
    ProxyPort {
        id: id.into(),
        ..ProxyPort::default()
    }
}

#[test]
fn new_port_skips_known_addresses_without_opening_any_socket() {
    let mut cfg = AppConfig {
        active_engine: proxyfilter_core::EngineMode::MixedInbound,
        ..Default::default()
    };
    // The main port holds the default, so the first of the range is offered.
    assert_eq!(
        super::suggest_address(&cfg, "127.0.0.1:8765"),
        "127.0.0.1:8761"
    );
    assert_eq!(
        super::suggest_address(&cfg, "127.0.0.1:9000"),
        "127.0.0.1:9000"
    );
    cfg.proxy_ports.push(ProxyPort {
        listen_addr: "[::1]:65535".into(),
        ..port("v6")
    });
    assert_eq!(super::suggest_address(&cfg, "[::1]:65535"), "[::1]:8765");
}

#[test]
fn route_choice_round_trips_through_a_port() {
    let mut p = port("p");
    RouteChoice::FollowRules.apply_to(&mut p);
    assert_eq!(RouteChoice::from_port(&p), RouteChoice::FollowRules);
    RouteChoice::Proxy("node-1".into()).apply_to(&mut p);
    assert_eq!(
        RouteChoice::from_port(&p),
        RouteChoice::Proxy("node-1".into())
    );
    RouteChoice::Direct.apply_to(&mut p);
    assert_eq!(RouteChoice::from_port(&p), RouteChoice::Direct);
}

#[test]
fn confirmation_expires_on_revision_change_or_missing_source() {
    let mut cfg = AppConfig::default();
    cfg.proxy_ports.push(port("a"));
    let ids = ["a".to_owned()].into_iter().collect();
    let confirm = Pending::Stop { ids, revision: 1 };
    assert!(confirm.matches(&cfg, 1));
    assert!(!confirm.matches(&cfg, 2));
    cfg.proxy_ports.clear();
    assert!(!confirm.matches(&cfg, 1));
}

#[test]
fn nonloopback_confirmation_only_for_routable_listen_addresses() {
    let mut p = port("p");
    p.listen_addr = "127.0.0.1:17891".into();
    assert!(!needs_nonloopback_confirmation(&p));
    p.listen_addr = "[::1]:17891".into();
    assert!(!needs_nonloopback_confirmation(&p));
    p.listen_addr = "192.0.2.10:17891".into();
    assert!(needs_nonloopback_confirmation(&p));
}

#[test]
fn new_and_edited_ports_have_distinct_confirmation_requirements() {
    let mut cfg = AppConfig::default();
    let mut value = port("a");
    value.listen_addr = "192.0.2.1:8000".into();
    value.enabled = true;
    let creation = Pending::Review {
        revision: 7,
        creating: true,
        candidate: Box::new(value.clone()),
        old_sources: None,
    };
    assert!(creation.matches(&cfg, 7));
    assert!(!creation.matches(&cfg, 8));
    let editing = Pending::Review {
        revision: 7,
        creating: false,
        candidate: Box::new(value.clone()),
        old_sources: Some("192.0.2.2".into()),
    };
    assert!(!editing.matches(&cfg, 7));
    cfg.proxy_ports.push(value);
    assert!(!creation.matches(&cfg, 7));
    assert!(editing.matches(&cfg, 7));
}
