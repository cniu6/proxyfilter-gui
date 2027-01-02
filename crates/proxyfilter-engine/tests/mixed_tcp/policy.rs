use super::*;

#[tokio::test]
async fn self_alias_target_and_selected_proxy_loop_fail_before_dialing() {
    timeout(LIMIT, async {
        let mixed = Mixed::new(RuleAction::Direct, vec![]).await;
        for host in ["127.0.0.1", "localhost", "[::ffff:127.0.0.1]"] {
            let mut client = mixed.client().await;
            connect(&mut client, &format!("{host}:{}", mixed.addr.port()), b"").await;
            expect(&mut client, b"HTTP/1.1 403").await;
        }
        let proxy = local().await;
        let node = node(&proxy, ProxyProtocol::Socks5);
        mixed.ctx.rules.hot_reload(
            vec![],
            vec![node.clone()],
            RuleAction::Proxy(node.id.clone()),
        );
        let mut client = mixed.client().await;
        connect(&mut client, &proxy.local_addr().unwrap().to_string(), b"").await;
        expect(&mut client, b"HTTP/1.1 403").await;
        let recursive = ProxyNode {
            port: mixed.addr.port(),
            ..node
        };
        mixed
            .ctx
            .rules
            .hot_reload(vec![], vec![recursive], RuleAction::Proxy("fixture".into()));
        let mut client = mixed.client().await;
        connect(&mut client, "no-lookup.invalid:443", b"").await;
        expect(&mut client, b"HTTP/1.1 403").await;
        assert_eq!(mixed.ctx.loop_guard.diagnostics().self_loops, 5);
        assert_eq!(mixed.ctx.telemetry.snapshot(10).blocked_connections, 5);
        mixed.stop().await;
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn whole_context_replacement_pins_open_sessions_and_blocks_new_clients() {
    timeout(LIMIT, async {
        let target = local().await;
        let reserved = local().await;
        let addr = reserved.local_addr().unwrap();
        drop(reserved);
        let engine = MixedInboundEngine::new();
        let before = context(addr, RuleAction::Direct, vec![]);
        engine.prepare(Arc::clone(&before)).unwrap();
        engine.start(Arc::clone(&before)).unwrap();
        assert!(engine
            .replace_context(context(
                target.local_addr().unwrap(),
                RuleAction::Block,
                vec![]
            ))
            .is_err());
        let mut old = TcpStream::connect(addr).await.unwrap();
        old.write_all(&[5, 1, 0]).await.unwrap();
        expect(&mut old, &[5, 0]).await;
        let after = context(addr, RuleAction::Block, vec![]);
        engine.replace_context(Arc::clone(&after)).unwrap();
        let mut new = TcpStream::connect(addr).await.unwrap();
        connect(&mut new, &target.local_addr().unwrap().to_string(), b"").await;
        expect(&mut new, b"HTTP/1.1 403").await;
        let port = target.local_addr().unwrap().port().to_be_bytes();
        old.write_all(&[5, 1, 0, 1, 127, 0, 0, 1, port[0], port[1], 42])
            .await
            .unwrap();
        let (mut remote, _) = target.accept().await.unwrap();
        expect(&mut old, &[5, 0]).await;
        expect(&mut remote, &[42]).await;
        assert_eq!(before.telemetry.snapshot(1).active_connections, 1);
        assert_eq!(after.telemetry.snapshot(1).blocked_connections, 1);
        engine.stop().unwrap();
        assert_eq!(before.telemetry.snapshot(1).active_connections, 0);
    })
    .await
    .unwrap();
}

fn dns(id: u8, qtype: u8) -> Vec<u8> {
    let query = vec![
        0, id, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0, 1, b'a', 0, 0, qtype, 0, 1,
    ];
    [vec![0, query.len() as u8], query].concat()
}

#[tokio::test]
async fn proxied_tcp_dns_checks_every_frame_before_writing_even_the_length_prefix() {
    timeout(LIMIT, async {
        for denied_type in [65, 1] {
            let proxy = local().await;
            let mixed = through(&proxy, ProxyProtocol::Http).await;
            let mut protection = AdvancedProtectionConfig {
                block_non_a_aaaa_dns_over_proxy: true,
                ..Default::default()
            };
            protection.loop_detection.burst_max_conns_per_target = 1;
            mixed.ctx.protection.store(Arc::new(protection));
            let mut client = mixed.client().await;
            let allowed = dns(1, 1);
            connect(&mut client, "dns.invalid:53", &allowed[..1]).await;
            let (mut upstream, _) = proxy.accept().await.unwrap();
            expect(
                &mut upstream,
                b"CONNECT dns.invalid:53 HTTP/1.1\r\nHost: dns.invalid:53\r\n\r\n",
            )
            .await;
            upstream.write_all(OK).await.unwrap();
            expect(&mut client, OK).await;
            client
                .write_all(&[&allowed[1..], &dns(2, denied_type)].concat())
                .await
                .unwrap();
            let mut delivered = vec![];
            upstream.read_to_end(&mut delivered).await.unwrap();
            assert_eq!(delivered, allowed);
            let diag = mixed.ctx.loop_guard.diagnostics();
            assert_eq!(diag.dns_type_blocks, u64::from(denied_type != 1));
            assert_eq!(diag.dns_loops, u64::from(denied_type == 1));
            let snap = mixed.ctx.telemetry.snapshot(1);
            assert_eq!(snap.proxy_up_bytes, allowed.len() as u64);
            assert_eq!(snap.blocked_connections, 1);
            mixed.stop().await;
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn direct_resolution_cannot_override_cidr_policies_or_duplicate_hits() {
    use proxyfilter_core::{RoutingRule, TransportProtocol};
    timeout(LIMIT, async {
        let target = local().await;
        let mixed = Mixed::new(RuleAction::Direct, vec![]).await;
        let rule = RoutingRule {
            id: "local-cidr".into(),
            name: "local-cidr".into(),
            enabled: true,
            priority: 50,
            processes: vec![],
            domains: vec![],
            cidrs: vec!["127.0.0.0/8".into(), "::1/128".into()],
            ports: vec![],
            protocol: TransportProtocol::Tcp,
            action: RuleAction::Block,
            via_nic: None,
            nic_missing_policy: Default::default(),
            udp_action: None,
            udp_egress: None,
            match_any_host: false,
            group: None,
            tags: vec![],
            hit_count: 0,
        };
        let fallback = RoutingRule {
            id: "all".into(),
            priority: 1,
            action: RuleAction::Direct,
            cidrs: vec![],
            ..rule.clone()
        };
        mixed
            .ctx
            .rules
            .hot_reload(vec![rule, fallback], vec![], RuleAction::Block);
        for host in ["localhost", "[::ffff:127.0.0.1]"] {
            let mut client = mixed.client().await;
            connect(
                &mut client,
                &format!("{host}:{}", target.local_addr().unwrap().port()),
                b"",
            )
            .await;
            expect(&mut client, b"HTTP/1.1 403").await;
        }
        let hits = mixed.ctx.rules.hit_snapshot();
        assert_eq!(hits["all"], 1);
        assert_eq!(hits["local-cidr"], 1);
        assert_eq!(mixed.ctx.telemetry.snapshot(2).blocked_connections, 2);
        assert!(timeout(Duration::from_millis(100), target.accept())
            .await
            .is_err());
        mixed.stop().await;
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn ipv6_loopback_direct_works_but_ipv4_proxy_guard_never_downgrades() {
    timeout(LIMIT, async {
        let Ok(target) = TcpListener::bind("[::1]:0").await else {
            // CI hosts may have disabled IPv6 entirely.
            return;
        };
        let authority = target.local_addr().unwrap().to_string();
        let mixed = Mixed::new(RuleAction::Direct, vec![]).await;
        let mut client = mixed.client().await;
        connect(&mut client, &authority, b"v6").await;
        let (mut server, _) = target.accept().await.unwrap();
        expect(&mut client, OK).await;
        expect(&mut server, b"v6").await;
        assert!(mixed.ctx.telemetry.snapshot(1).recent_connections[0].is_ipv6);
        mixed.stop().await;
        let proxy = local().await;
        let mixed = through(&proxy, ProxyProtocol::Http).await;
        let mut client = mixed.client().await;
        connect(&mut client, &authority, b"").await;
        expect(&mut client, b"HTTP/1.1 403").await;
        assert!(timeout(Duration::from_millis(100), target.accept())
            .await
            .is_err());
        assert!(timeout(Duration::from_millis(100), proxy.accept())
            .await
            .is_err());
        mixed.stop().await;
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn rule_level_via_nic_failure_never_reaches_the_upstream() {
    use proxyfilter_core::{RoutingRule, TransportProtocol};
    timeout(LIMIT, async {
        let proxy = local().await;
        let mixed = Mixed::new(RuleAction::Direct, vec![]).await;
        let upstream = node(&proxy, ProxyProtocol::Http);
        let rule = RoutingRule {
            id: "egress".into(),
            name: "egress".into(),
            enabled: true,
            priority: 50,
            processes: vec![],
            domains: vec![],
            cidrs: vec![],
            ports: vec![],
            protocol: TransportProtocol::Any,
            action: RuleAction::Proxy("fixture".into()),
            via_nic: Some("missing-nic".into()),
            nic_missing_policy: Default::default(),
            udp_action: None,
            udp_egress: None,
            match_any_host: false,
            group: None,
            tags: vec![],
            hit_count: 0,
        };
        mixed
            .ctx
            .rules
            .hot_reload(vec![rule], vec![upstream], RuleAction::Direct);
        let mut client = mixed.client().await;
        connect(&mut client, "example.test:443", b"").await;
        expect(&mut client, b"HTTP/1.1 502").await;
        // Interface binding fails before connect: the upstream sees nothing.
        assert!(timeout(Duration::from_millis(150), proxy.accept())
            .await
            .is_err());
        let stats = mixed.ctx.telemetry.snapshot(10);
        assert_eq!(stats.error_connections, 1);
        assert_eq!(stats.blocked_connections, 0);
        mixed.stop().await;
    })
    .await
    .unwrap();
}

#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
#[tokio::test]
async fn attributed_client_can_match_a_process_block_rule() {
    use proxyfilter_core::{RoutingRule, TransportProtocol};
    timeout(LIMIT, async {
        let target = local().await;
        let mixed = Mixed::new(RuleAction::Direct, vec![]).await;
        let executable = std::env::current_exe().unwrap();
        let name = executable.file_name().unwrap().to_str().unwrap().to_owned();
        let rule = RoutingRule {
            id: "local-app".into(),
            name: "local-app".into(),
            enabled: true,
            priority: 50,
            processes: vec![name],
            domains: vec![],
            cidrs: vec![],
            ports: vec![],
            protocol: TransportProtocol::Tcp,
            action: RuleAction::Block,
            via_nic: None,
            nic_missing_policy: Default::default(),
            udp_action: None,
            udp_egress: None,
            match_any_host: false,
            group: None,
            tags: vec![],
            hit_count: 0,
        };
        mixed
            .ctx
            .rules
            .hot_reload(vec![rule], vec![], RuleAction::Direct);
        let mut client = mixed.client().await;
        connect(&mut client, &target.local_addr().unwrap().to_string(), b"").await;
        expect(&mut client, b"HTTP/1.1 403").await;
        assert_eq!(mixed.ctx.rules.hit_snapshot()["local-app"], 1);
        assert_eq!(
            mixed.ctx.telemetry.snapshot(1).recent_connections[0].pid,
            std::process::id()
        );
        mixed.stop().await;
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn ipv6_listener_and_ipv6_upstream_forward_http_and_socks5_when_available() {
    timeout(LIMIT, async {
        let Ok(v6_upstream) = TcpListener::bind("[::1]:0").await else {
            return;
        };
        let v6_upstream_addr = v6_upstream.local_addr().unwrap();
        let Ok(reserved_listener) = TcpListener::bind("[::1]:0").await else {
            return;
        };
        let listen_addr = reserved_listener.local_addr().unwrap();
        drop(reserved_listener);

        let http_node = ProxyNode {
            ipsec_psk: None,
            id: "v6-http".into(),
            name: "v6-http".into(),
            protocol: ProxyProtocol::Http,
            host: "::1".into(),
            port: v6_upstream_addr.port(),
            username: None,
            password: None,
            cipher: None,
            tls_skip_verify: false,
            tls_fragment: false,
            supports_udp: false,
            bind_nic_id: None,
            dns: Vec::new(),
            tags: vec![],
            latency_ms: Some(1),
            healthy: true,
        };
        let socks_node = ProxyNode {
            ipsec_psk: None,
            id: "v6-socks".into(),
            name: "v6-socks".into(),
            protocol: ProxyProtocol::Socks5,
            host: "::1".into(),
            port: v6_upstream_addr.port(),
            username: None,
            password: None,
            cipher: None,
            tls_skip_verify: false,
            tls_fragment: false,
            supports_udp: false,
            bind_nic_id: None,
            dns: Vec::new(),
            tags: vec![],
            latency_ms: Some(1),
            healthy: true,
        };

        let ctx = context(
            listen_addr,
            RuleAction::Proxy("v6-http".into()),
            vec![http_node, socks_node],
        );
        let engine = MixedInboundEngine::new();
        engine.prepare(Arc::clone(&ctx)).unwrap();
        engine.start(Arc::clone(&ctx)).unwrap();

        let mut client = TcpStream::connect(listen_addr).await.unwrap();
        connect(&mut client, "v6-http.invalid:443", b"ping-http").await;
        let (mut up, _) = v6_upstream.accept().await.unwrap();
        expect(
            &mut up,
            b"CONNECT v6-http.invalid:443 HTTP/1.1\r\nHost: v6-http.invalid:443\r\n\r\n",
        )
        .await;
        up.write_all(OK).await.unwrap();
        expect(&mut client, OK).await;
        expect(&mut up, b"ping-http").await;
        up.write_all(b"pong-http").await.unwrap();
        expect(&mut client, b"pong-http").await;
        client.shutdown().await.unwrap();
        drop(up);

        ctx.rules.hot_reload(
            vec![],
            vec![ProxyNode {
                ipsec_psk: None,
                id: "v6-socks".into(),
                name: "v6-socks".into(),
                protocol: ProxyProtocol::Socks5,
                host: "::1".into(),
                port: v6_upstream_addr.port(),
                username: None,
                password: None,
                cipher: None,
                tls_skip_verify: false,
                tls_fragment: false,
                supports_udp: false,
                bind_nic_id: None,
                dns: Vec::new(),
                tags: vec![],
                latency_ms: Some(1),
                healthy: true,
            }],
            RuleAction::Proxy("v6-socks".into()),
        );
        let mut s_client = TcpStream::connect(listen_addr).await.unwrap();
        connect(&mut s_client, "v6-socks.invalid:443", b"ping-socks").await;
        let (mut s_up, _) = v6_upstream.accept().await.unwrap();
        expect(&mut s_up, &[5, 1, 0]).await;
        s_up.write_all(&[5, 0]).await.unwrap();
        // Domain SOCKS5 request ends with port 443.
        let mut req_buf = [0u8; 23];
        s_up.read_exact(&mut req_buf).await.unwrap();
        assert_eq!(&req_buf[..5], &[5, 1, 0, 3, 16]);
        assert_eq!(&req_buf[5..21], b"v6-socks.invalid");
        assert_eq!(&req_buf[21..23], &443u16.to_be_bytes());
        s_up.write_all(&[5, 0, 0, 1, 0, 0, 0, 0, 0, 0])
            .await
            .unwrap();
        expect(&mut s_client, OK).await;
        expect(&mut s_up, b"ping-socks").await;
        s_up.write_all(b"pong-socks").await.unwrap();
        expect(&mut s_client, b"pong-socks").await;
        s_client.shutdown().await.unwrap();
        drop(s_up);

        engine.stop().unwrap();
        let snap = ctx.telemetry.snapshot(4);
        assert_eq!(snap.proxy_up_bytes, 19);
        assert_eq!(snap.proxy_down_bytes, 19);
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn proxy_group_routes_tcp_streams_across_load_balanced_nodes() {
    use proxyfilter_core::{
        DefaultRulePolicy, ProxyGroup, ProxyGroupStrategy, RoutingRule, TransportProtocol,
    };
    timeout(LIMIT, async {
        let up_a = local().await;
        let up_b = local().await;
        let mixed = Mixed::new(RuleAction::Direct, vec![]).await;
        let mut na = node(&up_a, ProxyProtocol::Http);
        na.id = "na".into();
        na.healthy = true;
        na.latency_ms = Some(20);
        let mut nb = node(&up_b, ProxyProtocol::Http);
        nb.id = "nb".into();
        nb.healthy = true;
        nb.latency_ms = Some(30);
        let grp = ProxyGroup {
            id: "grp-lb".into(),
            name: "LB".into(),
            strategy: ProxyGroupStrategy::LoadBalance,
            members: vec!["na".into(), "nb".into()],
            ..Default::default()
        };
        let rule = RoutingRule {
            id: "via-group".into(),
            name: "via-group".into(),
            priority: 10,
            protocol: TransportProtocol::Tcp,
            action: RuleAction::Proxy("grp-lb".into()),
            ..Default::default()
        };
        mixed.ctx.rules.hot_reload_with_policy(
            vec![rule],
            vec![na, nb],
            vec![grp],
            RuleAction::Direct,
            DefaultRulePolicy::default(),
        );

        let mut c1 = mixed.client().await;
        connect(&mut c1, "one.example:443", b"req1").await;
        let (mut s1, _) = up_a.accept().await.unwrap();
        let mut buf = [0u8; 64];
        let n = s1.read(&mut buf).await.unwrap();
        assert!(std::str::from_utf8(&buf[..n])
            .unwrap()
            .contains("one.example:443"));
        s1.write_all(OK).await.unwrap();
        expect(&mut c1, OK).await;

        let mut c2 = mixed.client().await;
        connect(&mut c2, "two.example:443", b"req2").await;
        let (mut s2, _) = up_b.accept().await.unwrap();
        let n2 = s2.read(&mut buf).await.unwrap();
        assert!(std::str::from_utf8(&buf[..n2])
            .unwrap()
            .contains("two.example:443"));
        s2.write_all(OK).await.unwrap();
        expect(&mut c2, OK).await;

        mixed.stop().await;
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn a_busy_default_port_falls_back_only_when_it_may() {
    let holder = local().await;
    let busy = holder.local_addr().unwrap();

    // A port the user chose has no fallback: the start fails.
    let chosen = MixedInboundEngine::new();
    assert!(chosen
        .start(context(busy, RuleAction::Direct, vec![]))
        .is_err());
    assert_eq!(chosen.listen_address(), None);

    let mut ctx = context(busy, RuleAction::Direct, vec![]).as_ref().clone();
    // The first candidate is busy too, so the second one is taken.
    // Port 0 stands for "some free one", so no other test can take it first.
    ctx.stack.fallback_ports = vec![busy.port(), 0];
    let engine = MixedInboundEngine::new();
    engine.start(Arc::new(ctx)).unwrap();
    let bound = engine.listen_address().unwrap();
    assert_ne!(bound.port(), busy.port());
    TcpStream::connect(bound).await.unwrap();
    engine.stop().unwrap();
    assert_eq!(engine.listen_address(), None);
}
