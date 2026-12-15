use super::*;
use proxyfilter_core::{pac::local_pac, EngineMode};

async fn get(addr: SocketAddr, host: SocketAddr) -> String {
    let mut client = TcpStream::connect(addr).await.unwrap();
    client
        .write_all(format!("GET /proxy.pac HTTP/1.1\r\nHost: {host}\r\n\r\n").as_bytes())
        .await
        .unwrap();
    let mut reply = String::new();
    client.read_to_string(&mut reply).await.unwrap();
    reply
}

#[tokio::test]
async fn live_mode_change_is_atomic_and_old_tunnels_continue_with_their_original_policy() {
    timeout(LIMIT, async {
        let target = local().await;
        let other = target.local_addr().unwrap();
        let addr = local().await.local_addr().unwrap();
        let engine = MixedInboundEngine::new();
        let mixed = context(addr, RuleAction::Block, vec![]);
        let pac = context(addr, RuleAction::Direct, vec![]);
        engine.prepare(Arc::clone(&mixed)).unwrap();
        engine.start(Arc::clone(&mixed)).unwrap();
        assert!(!get(addr, addr).await.contains("FindProxyForURL"));
        assert!(engine.can_switch_in_place(EngineMode::SystemProxyPac));
        assert!(!engine.can_switch_in_place(EngineMode::Tun));
        assert!(engine
            .replace_mode_context(EngineMode::Tun, Arc::clone(&pac))
            .is_err());
        assert!(engine
            .replace_mode_context(
                EngineMode::SystemProxyPac,
                context(other, RuleAction::Direct, vec![])
            )
            .is_err());
        assert_eq!(engine.mode(), EngineMode::MixedInbound);
        assert!(get(addr, addr).await.starts_with("HTTP/1.1 400"));
        engine
            .replace_mode_context(EngineMode::SystemProxyPac, Arc::clone(&pac))
            .unwrap();
        assert_eq!(engine.mode(), EngineMode::SystemProxyPac);
        assert!(engine.name().contains("PAC"));
        assert!(engine.capabilities().udp);
        assert!(get(addr, other).await.starts_with("HTTP/1.1 400"));
        let reply = get(addr, addr).await;
        let (header, body) = reply.split_once("\r\n\r\n").unwrap();
        assert!(header.starts_with("HTTP/1.1 200 OK"));
        assert!(header.contains("Cache-Control: no-store"));
        assert!(header.contains("application/x-ns-proxy-autoconfig"));
        assert_eq!(body, local_pac(&addr.to_string()).unwrap());
        assert_eq!(pac.telemetry.snapshot(5).total_connections, 0);
        let mut tunnel = TcpStream::connect(addr).await.unwrap();
        connect(&mut tunnel, &other.to_string(), b"before").await;
        expect(&mut tunnel, OK).await;
        let (mut server, _) = target.accept().await.unwrap();
        expect(&mut server, b"before").await;
        engine
            .replace_mode_context(EngineMode::MixedInbound, Arc::clone(&mixed))
            .unwrap();
        assert_eq!(engine.mode(), EngineMode::MixedInbound);
        assert!(!engine.name().contains("PAC"));
        assert!(get(addr, addr).await.starts_with("HTTP/1.1 400"));
        let mut denied = TcpStream::connect(addr).await.unwrap();
        connect(&mut denied, &other.to_string(), b"").await;
        expect(&mut denied, b"HTTP/1.1 403").await;
        tunnel.write_all(b"after").await.unwrap();
        expect(&mut server, b"after").await;
        assert_eq!(
            pac.telemetry.snapshot(1).recent_connections[0].engine_used,
            EngineMode::SystemProxyPac
        );
        assert_eq!(
            mixed.telemetry.snapshot(1).recent_connections[0].engine_used,
            EngineMode::MixedInbound
        );
        engine.stop().unwrap();
        assert_eq!(pac.telemetry.snapshot(1).active_connections, 0);
        assert_eq!(engine.mode(), EngineMode::MixedInbound);
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn explicitly_created_pac_listener_handles_socks_and_denies_other_routes() {
    timeout(LIMIT, async {
        let addr = local().await.local_addr().unwrap();
        let ctx = context(addr, RuleAction::Block, vec![]);
        let engine = SystemProxyPacEngine::new();
        engine.start(Arc::clone(&ctx)).unwrap();
        assert_eq!(engine.mode(), EngineMode::SystemProxyPac);
        assert!(get(addr, addr)
            .await
            .ends_with(&local_pac(&addr.to_string()).unwrap()));
        let mut client = TcpStream::connect(addr).await.unwrap();
        client
            .write_all(&[5, 1, 0, 5, 1, 0, 1, 127, 0, 0, 1, 0, 80])
            .await
            .unwrap();
        expect(&mut client, &[5, 0, 5, 2]).await;
        assert_eq!(ctx.telemetry.snapshot(1).blocked_connections, 1);
        engine.stop().unwrap();
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn switching_back_to_mixed_revokes_pending_and_partial_pac_requests() {
    timeout(LIMIT, async {
        let addr = local().await.local_addr().unwrap();
        let ctx = context(addr, RuleAction::Block, vec![]);
        let engine = SystemProxyPacEngine::new();
        engine.start(Arc::clone(&ctx)).unwrap();
        let mut idle = TcpStream::connect(addr).await.unwrap();
        let mut partial = TcpStream::connect(addr).await.unwrap();
        partial
            .write_all(b"GET /proxy.pac HTTP/1.1\r\n")
            .await
            .unwrap();
        // A later successful request is a barrier for both pending accepts.
        assert!(get(addr, addr).await.contains("FindProxyForURL"));
        engine
            .replace_mode_context(EngineMode::MixedInbound, Arc::clone(&ctx))
            .unwrap();
        for (client, head) in [
            (&mut idle, "GET /proxy.pac HTTP/1.1\r\n"),
            (&mut partial, ""),
        ] {
            let _ = client
                .write_all(format!("{head}Host: {addr}\r\n\r\n").as_bytes())
                .await;
            let mut response = Vec::new();
            let _ = client.read_to_end(&mut response).await;
            assert!(!String::from_utf8_lossy(&response).contains("FindProxyForURL"));
        }
        assert!(get(addr, addr).await.starts_with("HTTP/1.1 400"));
        engine
            .replace_mode_context(EngineMode::SystemProxyPac, ctx)
            .unwrap();
        assert!(get(addr, addr).await.contains("FindProxyForURL"));
        engine.stop().unwrap();
    })
    .await
    .unwrap();
}
