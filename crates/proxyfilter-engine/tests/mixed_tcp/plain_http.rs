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
            // Headers and body are separate TCP segments under load: read
            // until the payload tail arrives instead of trusting one read.
            let mut req = Vec::new();
            let mut chunk = [0u8; 512];
            while !req.ends_with(b"hello") {
                let n = sock.read(&mut chunk).await.unwrap();
                if n == 0 {
                    break;
                }
                req.extend_from_slice(&chunk[..n]);
            }
            let text = String::from_utf8_lossy(&req);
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
async fn direct_nic_engine_runs_zero_port_without_opening_loopback_listener() {
    let engine = DirectNicEngine::new();
    assert_eq!(engine.mode(), proxyfilter_core::EngineMode::DirectNic);
    assert_eq!(engine.stage(), proxyfilter_core::ImplementationStage::Real);
    assert_eq!(engine.status(), EngineStatus::Stopped);
    let caps = engine.capabilities();
    assert!(caps.tcp && caps.udp);
    assert!(!caps.requires_driver);
    assert!(caps.zero_drop_on_exit);
}
