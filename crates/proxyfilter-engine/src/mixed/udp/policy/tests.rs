use super::*;
use proxyfilter_core::RuleEngine;

fn policy(udp_policy: UdpPolicy, quic_policy: QuicFallbackPolicy) -> Policy {
    Policy {
        rules: RuleEngine::new(vec![], vec![], RuleAction::Direct).snapshot(),
        protection: Arc::new(AdvancedProtectionConfig {
            udp_policy,
            ..Default::default()
        }),
        dns: Arc::new(DnsAndLeakConfig {
            quic_policy,
            ..Default::default()
        }),
    }
}

#[test]
fn udp_route_and_port_443_settings_are_intersected() {
    use QuicFallbackPolicy::*;
    use UdpPolicy::*;
    for (udp, quic, direct, proxy, direct443, proxy443) in [
        (
            BlockAllUdpOnRuleMatch,
            DirectUdp,
            false,
            false,
            false,
            false,
        ),
        (BlockQuic443OnRuleMatch, DirectUdp, true, true, false, false),
        (BypassUdp, DropUdp443ToForceTcp, true, false, false, false),
        (BypassUdp, DirectUdp, true, false, true, false),
        (BypassUdp, ProxyOverSocks5Udp, true, false, false, false),
        (ProxyUdpViaSocks5, DirectUdp, false, true, false, false),
        (
            ProxyUdpViaSocks5,
            ProxyOverSocks5Udp,
            false,
            true,
            false,
            true,
        ),
    ] {
        let policy = policy(udp, quic);
        assert_eq!(!policy.rejects(53, false), direct);
        assert_eq!(!policy.rejects(53, true), proxy);
        assert_eq!(!policy.rejects(443, false), direct443);
        assert_eq!(!policy.rejects(443, true), proxy443);
    }
}

#[test]
fn ipv6_leak_guard_and_idle_limits_apply_before_sending() {
    let mut cfg = policy(
        UdpPolicy::ProxyUdpViaSocks5,
        QuicFallbackPolicy::ProxyOverSocks5Udp,
    );
    let target = Target {
        host: "::1".into(),
        port: 1,
    };
    let v4 = "127.0.0.1".parse().unwrap();
    assert!(cfg.blocks_ipv6(&target, v4));
    assert!(cfg.blocks_ipv6(&target, "::ffff:127.0.0.1".parse().unwrap()));
    assert!(!cfg.blocks_ipv6(&target, "::1".parse().unwrap()));
    Arc::make_mut(&mut cfg.dns).ipv6_policy = Ipv6LeakPolicy::DualStack;
    assert!(!cfg.blocks_ipv6(&target, v4));
    Arc::make_mut(&mut cfg.dns).udp_session_timeout_secs = u64::MAX;
    assert_eq!(cfg.idle().as_secs(), 86_400);
    Arc::make_mut(&mut cfg.dns).udp_session_timeout_secs = 0;
    assert_eq!(cfg.idle().as_secs(), 1);
}

#[test]
fn follow_rules_permits_direct_and_proxied_udp_including_443() {
    let policy = policy(UdpPolicy::FollowRules, QuicFallbackPolicy::FollowRules);
    for port in [53u16, 443u16, 8443u16] {
        assert!(!policy.rejects(port, false), "direct UDP:{port} allowed");
        assert!(!policy.rejects(port, true), "proxied UDP:{port} allowed");
    }
}
