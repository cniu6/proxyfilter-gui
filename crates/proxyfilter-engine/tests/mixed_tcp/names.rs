//! Domain rules for clients that hand over an address instead of a name.

use super::*;
use proxyfilter_core::RoutingRule;

const REQUEST: &[u8] = b"GET / HTTP/1.1\r\nHost: www.site.test\r\n\r\n";
/// SOCKS5 reply sent before the destination is chosen.
const CONFIRMED: &[u8] = &[5, 0, 0, 1, 0, 0, 0, 0, 0, 0];

fn site(action: RuleAction) -> RoutingRule {
    RoutingRule {
        id: "site".into(),
        name: "site".into(),
        enabled: true,
        priority: 10,
        domains: vec!["*.site.test".into()],
        action,
        ..Default::default()
    }
}

async fn with_rule(action: RuleAction, proxies: Vec<ProxyNode>) -> Mixed {
    let mixed = Mixed::new(RuleAction::Direct, vec![]).await;
    mixed
        .ctx
        .rules
        .hot_reload(vec![site(action)], proxies, RuleAction::Direct);
    mixed
}

async fn socks(client: &mut TcpStream, dst: SocketAddr) {
    let SocketAddr::V4(v4) = dst else { panic!() };
    client.write_all(&[5, 1, 0]).await.unwrap();
    expect(client, &[5, 0]).await;
    let mut request = vec![5, 1, 0, 1];
    request.extend_from_slice(&v4.ip().octets());
    request.extend_from_slice(&v4.port().to_be_bytes());
    client.write_all(&request).await.unwrap();
}

#[tokio::test]
async fn a_blocked_site_is_refused_although_only_its_address_was_given() {
    timeout(LIMIT, async {
        let target = local().await;
        let dst = target.local_addr().unwrap();
        let mixed = with_rule(RuleAction::Block, vec![]).await;
        let mut client = mixed.client().await;
        socks(&mut client, dst).await;
        expect(&mut client, CONFIRMED).await;
        client.write_all(REQUEST).await.unwrap();
        let err = client.read(&mut [0]).await.unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::ConnectionReset);
        let snap = mixed.ctx.telemetry.snapshot(1);
        assert_eq!(snap.blocked_connections, 1);
        assert_eq!(snap.recent_connections[0].dst_host, "www.site.test");

        // The same over HTTP CONNECT; another site keeps going direct.
        let mut client = mixed.client().await;
        connect(&mut client, &dst.to_string(), b"").await;
        expect(&mut client, OK).await;
        client
            .write_all(b"GET / HTTP/1.1\r\nHost: other.test\r\n\r\n")
            .await
            .unwrap();
        let (mut server, _) = target.accept().await.unwrap();
        expect(&mut server, b"GET / HTTP/1.1\r\nHost: other.test\r\n\r\n").await;
        server.write_all(b"hi").await.unwrap();
        expect(&mut client, b"hi").await;
        mixed.stop().await;
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn a_proxied_site_is_requested_by_the_name_that_decided() {
    timeout(LIMIT, async {
        let proxy = local().await;
        let node = node(&proxy, ProxyProtocol::Http);
        let mixed = with_rule(RuleAction::Proxy(node.id.clone()), vec![node]).await;
        let mut client = mixed.client().await;
        socks(&mut client, "192.0.2.7:80".parse().unwrap()).await;
        expect(&mut client, CONFIRMED).await;
        client.write_all(REQUEST).await.unwrap();
        let (mut upstream, _) = proxy.accept().await.unwrap();
        expect(&mut upstream, b"CONNECT www.site.test:80 HTTP/1.1\r\n").await;
        expect(&mut upstream, b"Host: www.site.test:80\r\n\r\n").await;
        upstream.write_all(OK).await.unwrap();
        expect(&mut upstream, REQUEST).await;
        drop((upstream, client));
        mixed.stop().await;
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn a_server_that_speaks_first_and_a_client_without_name_rules_are_served() {
    timeout(LIMIT, async {
        let target = local().await;
        let dst = target.local_addr().unwrap();
        let mixed = with_rule(RuleAction::Block, vec![]).await;
        let mut client = mixed.client().await;
        socks(&mut client, dst).await;
        expect(&mut client, CONFIRMED).await;
        let (mut server, _) = target.accept().await.unwrap();
        server.write_all(b"220 ready").await.unwrap();
        expect(&mut client, b"220 ready").await;

        // Without a rule that needs a name the reply still waits for the dial.
        drop(target);
        mixed
            .ctx
            .rules
            .hot_reload(vec![], vec![], RuleAction::Direct);
        let mut client = mixed.client().await;
        socks(&mut client, dst).await;
        let mut reply = [0u8; 2];
        client.read_exact(&mut reply).await.unwrap();
        assert_eq!(reply, [5, 1]);
        mixed.stop().await;
    })
    .await
    .unwrap();
}
