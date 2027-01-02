use super::*;

#[tokio::test]
async fn upstream_http_tunnel_preserves_both_buffered_tails_and_remote_domain() {
    timeout(LIMIT, async {
        let proxy = local().await;
        let mixed = through(&proxy, ProxyProtocol::Http).await;
        let mut client = mixed.client().await;
        connect(&mut client, "no-lookup.invalid:443", b"early payload").await;
        let (mut upstream, _) = proxy.accept().await.unwrap();
        expect(
            &mut upstream,
            b"CONNECT no-lookup.invalid:443 HTTP/1.1\r\nHost: no-lookup.invalid:443\r\n\r\n",
        )
        .await;
        upstream.write_all(b"HTTP/1.1 20").await.unwrap();
        tokio::task::yield_now().await;
        upstream
            .write_all(b"0 OK\r\nServer: fixture\r\n\r\n\xffhello")
            .await
            .unwrap();
        expect(&mut client, OK).await;
        expect(&mut client, b"\xffhello").await;
        expect(&mut upstream, b"early payload").await;
        let snap = mixed.ctx.telemetry.snapshot(3);
        assert_eq!((snap.proxy_up_bytes, snap.proxy_down_bytes), (13, 6));
        assert_eq!((snap.direct_up_bytes, snap.direct_down_bytes), (0, 0));
        assert_eq!(snap.per_proxy_bytes.get("fixture"), Some(&19));
        mixed.stop().await;
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn socks_tunnel_handles_pipelining_and_pins_rule_and_proxy_at_accept() {
    timeout(LIMIT, async {
        let proxy = local().await;
        let mixed = through(&proxy, ProxyProtocol::Socks5).await;
        let mut client = mixed.client().await;
        client.write_all(&[5, 2, 2, 0]).await.unwrap();
        expect(&mut client, &[5, 0]).await;
        // Receiving the greeting proves this connection has already been accepted.
        mixed
            .ctx
            .rules
            .hot_reload(vec![], vec![], RuleAction::Block);
        let request = [5, 1, 0, 1, 127, 0, 0, 1, 1, 187];
        client
            .write_all(&[request.as_slice(), b"xyz"].concat())
            .await
            .unwrap();
        let (mut upstream, _) = proxy.accept().await.unwrap();
        expect(&mut upstream, &[5, 1, 0]).await;
        upstream.write_all(&[5, 0]).await.unwrap();
        expect(&mut upstream, &request).await;
        upstream
            .write_all(&[5, 0, 0, 3, 3, b'a', b'.', b'b', 0, 1, b'!'])
            .await
            .unwrap();
        expect(&mut upstream, b"xyz").await;
        expect(&mut client, &[5, 0, 0, 1]).await;
        client.read_exact(&mut [0; 6]).await.unwrap();
        expect(&mut client, b"!").await;
        let mut blocked = mixed.client().await;
        client.shutdown().await.unwrap();
        blocked
            .write_all(&[&[5, 1, 0][..], &request].concat())
            .await
            .unwrap();
        expect(&mut blocked, &[5, 0, 5, 2]).await;
        mixed.stop().await;
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn missing_invalid_auth_and_unbound_routes_cannot_silently_connect() {
    timeout(LIMIT, async {
        let target = local().await;
        let proxy = local().await;
        let proxy_node = node(&proxy, ProxyProtocol::Socks5);
        let proxy_action = RuleAction::Proxy("fixture".into());
        let mut cases = vec![
            (proxy_action.clone(), vec![]),
            (RuleAction::DirectNic("missing-nic".into()), vec![]),
            (RuleAction::Block, vec![]),
        ];
        // Structurally invalid protocol/credential/TLS/cipher combinations must
        // fail closed before dialing anything.
        for config in [
            ProxyNode {
                protocol: ProxyProtocol::Shadowsocks,
                ..proxy_node.clone()
            },
            ProxyNode {
                protocol: ProxyProtocol::Socks4a,
                username: Some("u".into()),
                password: Some("p".into()),
                ..proxy_node.clone()
            },
            ProxyNode {
                tls_skip_verify: true,
                ..proxy_node.clone()
            },
            ProxyNode {
                password: Some("unused".into()),
                cipher: None,
                tls_skip_verify: false,
                tls_fragment: false,
                ..proxy_node.clone()
            },
            ProxyNode {
                bind_nic_id: Some("missing-nic".into()),
                dns: Vec::new(),
                ..proxy_node
            },
        ] {
            cases.push((proxy_action.clone(), vec![config]));
        }
        for (action, nodes) in cases {
            let mixed = Mixed::new(action, nodes).await;
            let mut client = mixed.client().await;
            connect(&mut client, &target.local_addr().unwrap().to_string(), b"").await;
            let mut status = [0; 12];
            client.read_exact(&mut status).await.unwrap();
            assert!(matches!(&status, b"HTTP/1.1 403" | b"HTTP/1.1 502"));
            let snap = mixed.ctx.telemetry.snapshot(10);
            assert_eq!(snap.recent_connections.len(), 1);
            assert!(matches!(
                snap.recent_connections[0].state,
                ConnectionState::Blocked | ConnectionState::Error
            ));
            assert_eq!((snap.total_up_bytes, snap.total_down_bytes), (0, 0));
            mixed.stop().await;
        }
        assert!(timeout(Duration::from_millis(100), target.accept())
            .await
            .is_err());
        assert!(timeout(Duration::from_millis(100), proxy.accept())
            .await
            .is_err());
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn bad_proxy_status_cannot_acknowledge_the_client_tunnel() {
    timeout(LIMIT, async {
        let proxy = local().await;
        for response in [
            b"HTTP/1.1 407 Not 200\r\nX: 200\r\n\r\n".as_slice(),
            &[5, 2],
            &[4, 0],
            &[5, 0, 5, 2, 0, 1],
            &[5, 0, 5, 0, 255, 1],
            &[5, 0, 5, 0, 0, 17],
        ] {
            let http = response.starts_with(b"HTTP");
            let mixed = through(
                &proxy,
                if http {
                    ProxyProtocol::Http
                } else {
                    ProxyProtocol::Socks5
                },
            )
            .await;
            let mut client = mixed.client().await;
            connect(&mut client, "bad-status.invalid:80", b"").await;
            let (mut upstream, _) = proxy.accept().await.unwrap();
            upstream.write_all(response).await.unwrap();
            expect(&mut client, b"HTTP/1.1 502").await;
            assert_eq!(
                mixed.ctx.telemetry.snapshot(1).recent_connections[0].state,
                ConnectionState::Error
            );
            mixed.stop().await;
        }
    })
    .await
    .unwrap();
}
