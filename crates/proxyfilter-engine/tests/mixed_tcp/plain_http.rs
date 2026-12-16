use super::*;
use proxyfilter_engine::direct_nic::DirectNicEngine;

#[tokio::test]
async fn plain_http_get_and_post_forward_end_to_end_and_account_bytes() {
    timeout(LIMIT, async {
        let origin = local().await;
        let origin_addr = origin.local_addr().unwrap();
        let mixed = Mixed::new(RuleAction::Direct, vec![]).await;

        let server = tokio::spawn(async move {
            let (mut sock, _) = origin.accept().await.unwrap();
            let mut req = vec![0u8; 512];
            let n = sock.read(&mut req).await.unwrap();
            let text = String::from_utf8_lossy(&req[..n]);
            assert!(text.starts_with("POST /echo?x=1 HTTP/1.1\r\n"));
            assert!(!text.contains("Proxy-Connection"));
            assert!(text.ends_with("hello"));
            sock.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok")
                .await
                .unwrap();
            sock.shutdown().await.unwrap();
        });

        let mut client = TcpStream::connect(mixed.addr).await.unwrap();
        client
            .write_all(
                format!(
                    "POST http://{origin_addr}/echo?x=1 HTTP/1.1\r\n\
                     Host: {origin_addr}\r\n\
                     Proxy-Connection: keep-alive\r\n\
                     Content-Length: 5\r\n\r\nhello"
                )
                .as_bytes(),
            )
            .await
            .unwrap();
        let mut resp = String::new();
        client.read_to_string(&mut resp).await.unwrap();
        server.await.unwrap();
        assert!(resp.starts_with("HTTP/1.1 200 OK"));
        assert!(resp.ends_with("\r\n\r\nok"));

        let snap = mixed.ctx.telemetry.snapshot(5);
        assert_eq!(snap.total_connections, 1);
        assert!(snap.total_up_bytes > 0 && snap.total_down_bytes > 0);
        mixed.stop().await;
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn plain_http_blocked_rule_returns_403_without_dialing() {
    timeout(LIMIT, async {
        let origin = local().await;
        let origin_addr = origin.local_addr().unwrap();
        let mixed = Mixed::new(RuleAction::Block, vec![]).await;

        let mut client = TcpStream::connect(mixed.addr).await.unwrap();
        client
            .write_all(
                format!("GET http://{origin_addr}/secret HTTP/1.1\r\nHost: {origin_addr}\r\n\r\n")
                    .as_bytes(),
            )
            .await
            .unwrap();
        let mut resp = String::new();
        client.read_to_string(&mut resp).await.unwrap();
        assert!(resp.starts_with("HTTP/1.1 403 Forbidden"));
        assert_eq!(mixed.ctx.telemetry.snapshot(5).blocked_connections, 1);
        mixed.stop().await;
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn direct_nic_engine_runs_loopback_and_records_engine_mode() {
    timeout(LIMIT, async {
        let origin = local().await;
        let origin_addr = origin.local_addr().unwrap();
        let addr = local().await.local_addr().unwrap();
        let ctx = context(addr, RuleAction::Direct, vec![]);
        let engine = DirectNicEngine::new();
        engine.prepare(Arc::clone(&ctx)).unwrap();
        engine.start(Arc::clone(&ctx)).unwrap();
        assert_eq!(engine.status(), EngineStatus::Running);

        let server = tokio::spawn(async move {
            let (mut sock, _) = origin.accept().await.unwrap();
            let mut buf = [0u8; 4];
            sock.read_exact(&mut buf).await.unwrap();
            assert_eq!(&buf, b"ping");
            sock.write_all(b"pong").await.unwrap();
        });

        let mut client = TcpStream::connect(addr).await.unwrap();
        connect(&mut client, &origin_addr.to_string(), b"ping").await;
        expect(&mut client, OK).await;
        expect(&mut client, b"pong").await;
        server.await.unwrap();

        let snap = ctx.telemetry.snapshot(5);
        assert_eq!(
            snap.recent_connections[0].engine_used,
            proxyfilter_core::EngineMode::DirectNic
        );
        engine.stop().unwrap();
        assert_eq!(engine.status(), EngineStatus::Stopped);
    })
    .await
    .unwrap();
}
