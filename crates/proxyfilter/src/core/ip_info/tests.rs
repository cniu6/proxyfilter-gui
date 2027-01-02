//! Unit tests for local classification, cache invalidation and provider parsing.

use super::*;

use proxyfilter_core::ProxyProtocol;

fn node(id: &str, host: &str, port: u16, nic: Option<&str>) -> ProxyNode {
    ProxyNode {
        ipsec_psk: None,
        id: id.to_owned(),
        name: id.to_owned(),
        protocol: ProxyProtocol::Socks5,
        host: host.to_owned(),
        port,
        username: None,
        password: None,
        cipher: None,
        tls_skip_verify: false,
        tls_fragment: false,
        supports_udp: true,
        bind_nic_id: nic.map(str::to_owned),
        dns: Vec::new(),
        tags: vec![],
        latency_ms: None,
        healthy: false,
    }
}

#[test]
fn private_and_reserved_addresses_are_all_local() {
    for text in [
        "127.0.0.1",
        "10.0.0.1",
        "172.16.5.4",
        "192.168.1.1",
        "169.254.1.2",
        "100.64.0.1",
        "192.0.2.10",
        "198.51.100.7",
        "203.0.113.5",
        "::1",
        "fc00::1",
        "fe80::1",
        "2001:db8::1",
    ] {
        assert!(is_local(text.parse().unwrap()), "{text} should stay local");
    }
    // Benchmark ranges are not public egress addresses either.
    assert!(is_local("198.18.0.1".parse().unwrap()));
}

#[test]
fn every_endpoint_field_invalidates_the_cache() {
    let base = node("n", "127.0.0.1", 1080, None);
    let endpoint = Endpoint::from_node(&base);
    assert_eq!(
        endpoint,
        Endpoint::from_node(&node("n", "127.0.0.1", 1080, None))
    );
    assert_ne!(
        endpoint,
        Endpoint::from_node(&node("n", "127.0.0.2", 1080, None))
    );
    let mut changed = node("n", "127.0.0.1", 1080, None);
    changed.protocol = ProxyProtocol::Http;
    assert_ne!(endpoint, Endpoint::from_node(&changed));
    let changed = node("n", "127.0.0.1", 1081, None);
    assert_ne!(endpoint, Endpoint::from_node(&changed));
    assert_ne!(
        endpoint,
        Endpoint::from_node(&node("n", "127.0.0.1", 1080, Some("nic-1")))
    );
    let mut fragmented = node("n", "127.0.0.1", 1080, None);
    fragmented.tls_fragment = true;
    assert_ne!(endpoint, Endpoint::from_node(&fragmented));
}

#[test]
fn retaining_a_config_drops_removed_and_changed_results() {
    let cache = Arc::new(IpCache::default());
    let first = node("a", "127.0.0.1", 1080, None);
    let keep = node("b", "127.0.0.1", 1081, None);
    {
        let mut inner = cache.inner.lock();
        for n in [&first, &keep] {
            inner.nodes.insert(
                n.id.clone(),
                NodeSlot {
                    path: vec![Endpoint::from_node(n)],
                    epoch: 1,
                    running: None,
                    cached: Some(Cached {
                        exit: CachedExit::Ok(NodeIps {
                            v4: Some("203.0.113.9".parse().unwrap()),
                            v6: None,
                            running: false,
                            failed: false,
                        }),
                        observed_at: Instant::now(),
                    }),
                },
            );
        }
    }
    let cfg = AppConfig {
        proxies: vec![node("b", "127.0.0.1", 1082, None)],
        ..Default::default()
    };
    cache.retain(&cfg);
    assert_eq!(cache.node_state("a", None), NodeIps::default());
    assert_eq!(cache.node_state("b", None).v4, None);
    assert!(!cache.inner.lock().nodes.contains_key("b"));
}

#[test]
fn a_chain_answer_is_shown_only_for_the_path_it_took() {
    let cache = Arc::new(IpCache::default());
    let mut cfg = AppConfig {
        proxies: vec![
            node("a", "127.0.0.1", 1080, None),
            node("b", "127.0.0.1", 1081, None),
        ],
        proxy_chains: vec![proxyfilter_core::ProxyChain {
            id: "c".into(),
            name: "c".into(),
            hops: vec!["a".into(), "b".into()],
            ..Default::default()
        }],
        ..Default::default()
    };
    let through = |cfg: &AppConfig| path(route_to(cfg, "c").unwrap().as_ref());
    let taken = through(&cfg);
    assert_eq!(taken.len(), 2);
    let epoch = cache.next_generation();
    cache.inner.lock().nodes.insert(
        "c".into(),
        NodeSlot {
            path: taken.clone(),
            epoch,
            running: None,
            cached: None,
        },
    );
    let exit = Some("1.1.1.1".parse().unwrap());
    let found = NodeIps {
        v4: exit,
        ..Default::default()
    };
    cache.finish_node("c".into(), taken.clone(), epoch, Ok(found));
    assert_eq!(cache.node_state("c", Some(&taken)).v4, exit);
    // Reordered hops are another route: the address does not carry over.
    cfg.proxy_chains[0].hops.reverse();
    let reversed = through(&cfg);
    assert_ne!(taken, reversed);
    assert_eq!(cache.node_state("c", Some(&reversed)).v4, None);
    cache.retain(&cfg);
    assert!(!cache.inner.lock().nodes.contains_key("c"));
    // A kept answer comes back for the same hops in the same order.
    cfg.proxy_chains[0].hops.reverse();
    cache.retain(&cfg);
    assert_eq!(cache.node_state("c", Some(&taken)).v4, exit);
}

#[test]
fn finishing_a_stale_generation_never_publishes_its_address() {
    let cache = Arc::new(IpCache::default());
    let n = node("n", "127.0.0.1", 1080, None);
    let route = vec![Endpoint::from_node(&n)];
    let epoch = cache.next_generation();
    {
        let mut inner = cache.inner.lock();
        inner.nodes.insert(
            n.id.clone(),
            NodeSlot {
                path: route.clone(),
                epoch,
                running: None,
                cached: None,
            },
        );
    }
    // A newer endpoint generation replaced the slot while the task ran.
    let _ = cache.next_generation();
    {
        let mut inner = cache.inner.lock();
        inner.nodes.get_mut("n").unwrap().epoch = epoch + 1;
    }
    cache.finish_node(
        n.id.clone(),
        route,
        epoch,
        Ok(NodeIps {
            v4: Some("203.0.113.8".parse().unwrap()),
            v6: None,
            running: false,
            failed: false,
        }),
    );
    assert_eq!(cache.node_state("n", None).v4, None);
}

#[test]
fn failed_exit_never_keeps_an_old_or_local_address() {
    let cache = Arc::new(IpCache::default());
    let n = node("n", "127.0.0.1", 1080, None);
    let route = vec![Endpoint::from_node(&n)];
    let epoch = cache.next_generation();
    {
        let mut inner = cache.inner.lock();
        inner.nodes.insert(
            n.id.clone(),
            NodeSlot {
                path: route.clone(),
                epoch,
                running: None,
                cached: Some(Cached {
                    exit: CachedExit::Ok(NodeIps {
                        v4: Some("203.0.113.7".parse().unwrap()),
                        v6: None,
                        running: false,
                        failed: false,
                    }),
                    observed_at: Instant::now(),
                }),
            },
        );
    }
    cache.finish_node(
        n.id.clone(),
        route,
        epoch,
        Err(Problem::new(tr::err_node_tunnel, "PF7008")),
    );
    let state = cache.node_state("n", None);
    assert_eq!(state.v4, None);
    assert_eq!(state.v6, None);
    assert!(state.failed);
    assert!(!cache.log.snapshot("PF7008", None, 5).entries.is_empty());
}

#[test]
fn geo_payloads_from_both_fixed_providers_normalize() {
    let ipapi = r#"{"country_code":"JP","country_name":"Example","region":"Region","city":"Town","org":"AS1 Example","asn":"AS1"}"#;
    let payload: GeoPayload = serde_json::from_str(ipapi).unwrap();
    let attribution = payload.attribution("ipapi.co").unwrap();
    assert_eq!(attribution.country.as_deref(), Some("Example"));
    assert_eq!(attribution.country_code.unwrap().flag(), "🇯🇵");
    assert_eq!(attribution.isp.as_deref(), Some("AS1 Example"));
    assert_eq!(attribution.asn.as_deref(), Some("AS1"));
    let ipwho = r#"{"success":false,"country":"Example"}"#;
    let payload: GeoPayload = serde_json::from_str(ipwho).unwrap();
    assert!(payload.attribution("ipwho.is").is_none());
    let nested = r#"{"success":true,"countryCode":"us","country":"Example","connection":{"isp":"Carrier","asn":"AS9"}}"#;
    let payload: GeoPayload = serde_json::from_str(nested).unwrap();
    let attribution = payload.attribution("ipwho.is").unwrap();
    assert_eq!(attribution.isp.as_deref(), Some("Carrier"));
    assert_eq!(attribution.asn.as_deref(), Some("AS9"));
    assert_eq!(attribution.country_code.unwrap().flag(), "🇺🇸");
    assert!(super::CountryCode::parse("United States").is_none());
}

#[test]
fn queued_node_lookups_are_bounded_deduplicated_and_cancelled_on_shutdown() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = AppConfig {
        auto_start_listener: false,
        ..Default::default()
    };
    proxyfilter_core::PersistenceStore::new(dir.path())
        .save_config(&cfg)
        .unwrap();
    let core = UnifiedCore::initialize(
        dir.path().into(),
        proxyfilter_engine::EngineRegistry::with_defaults(),
        super::super::BootOptions {
            process: false,
            respect_auto_start: true,
        },
        None,
    )
    .unwrap();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let mut config = cfg;
    config.proxies = (0..=MAX_CACHED_NODES)
        .map(|i| node(&format!("n{i}"), "127.0.0.1", port, None))
        .collect();
    core.apply_config(config).unwrap();
    assert!(core.refresh_node_ips(&[]).is_err());
    let cache = &core.lifecycle.ip_info;
    assert!(cache.inner.lock().nodes.is_empty());
    let ids = (0..8).map(|i| format!("n{i}")).collect::<Vec<_>>();
    assert_eq!(core.refresh_node_ips(&ids).unwrap(), 8);
    assert_eq!(core.refresh_node_ips(&ids).unwrap(), 0);
    assert_eq!(cache.inner.lock().pending.len(), 4);
    assert!(ids.iter().all(|id| core.node_ips(id).running));
    core.lookup_ip("::ffff:127.0.0.1").unwrap();
    assert!(matches!(
        core.ip_lookup(),
        LookupState::Local(IpAddr::V4(_))
    ));
    core.shutdown().unwrap();
    assert!(cache.inner.lock().pending.is_empty());
    assert!(cache.inner.lock().nodes.is_empty());
    assert!(core.lookup_ip("::1").is_err());
    assert!(core.refresh_own_ips().is_err());
    assert!(core.refresh_node_ips(&ids).is_err());
}

#[test]
fn provider_cooldown_blocks_retries_until_it_expires() {
    let state = ProviderState::default();
    let now = Instant::now();
    assert!(state.ready("one", now));
    state.cool_down("one");
    assert!(!state.ready("one", now));
    assert!(state.ready("two", now));
    assert!(state.ready("one", now + PROVIDER_COOLDOWN + Duration::from_secs(1)));
}

#[test]
fn one_family_is_still_a_usable_exit_and_cgnat_stays_local() {
    let v4 = "1.1.1.1".parse().unwrap();
    let v6 = "2606:4700:4700::1111".parse().unwrap();
    let err = Problem::new(tr::err_provider_timeout, "PF7003");
    let result = node::combine(Ok(v4), Err(err)).unwrap();
    assert_eq!(result.v4.map(IpAddr::V4), Some(v4));
    assert!(result.v6.is_none());
    let result = node::combine(Err(err), Ok(v6)).unwrap();
    assert_eq!(result.v6.map(IpAddr::V6), Some(v6));
    assert!(result.v4.is_none());
    for ip in [
        "100.127.255.255",
        "::ffff:100.64.0.1",
        "192.0.0.1",
        "3fff::1",
    ] {
        assert!(is_local(ip.parse().unwrap()));
    }
    assert!(!is_local("100.1.0.1".parse().unwrap()));
    assert!(providers::parse_echo(b"192.168.1.3").is_none());
    let payload: GeoPayload = serde_json::from_str(
        r#"{"country":"US","country_name":"United States","connection":{"asn":42}}"#,
    )
    .unwrap();
    let data = payload.attribution("example").unwrap();
    assert_eq!(data.asn.as_deref(), Some("AS42"));
    assert_eq!(data.country.as_deref(), Some("United States"));
}
