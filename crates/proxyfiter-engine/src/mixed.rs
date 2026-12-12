use crate::{
    EngineCapabilities, EngineContext, EngineStatus, LoopCheckDecision, TrafficEngine,
};
use anyhow::Result;
use parking_lot::RwLock;
use proxyfiter_core::{
    ConnectionRecord, ConnectionState, EngineMode, FlowQuery, ImplementationStage, Ipv6LeakPolicy,
    ProxyProtocol, RuleAction, TransportProtocol,
};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Instant, SystemTime, UNIX_EPOCH};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;

static NEXT_CONN_ID: AtomicU64 = AtomicU64::new(100);

/// Local Mixed HTTP CONNECT / SOCKS5 inbound proxy server.
/// Real verified TCP relay wired directly to `RuleEngine`, `LoopGuard`, and `TelemetryStore`.
pub struct MixedInboundEngine {
    status: RwLock<EngineStatus>,
    shutdown_tx: RwLock<Option<watch::Sender<bool>>>,
}

impl Default for MixedInboundEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl MixedInboundEngine {
    pub fn new() -> Self {
        Self {
            status: RwLock::new(EngineStatus::Stopped),
            shutdown_tx: RwLock::new(None),
        }
    }
}

impl TrafficEngine for MixedInboundEngine {
    fn mode(&self) -> EngineMode {
        EngineMode::MixedInbound
    }

    fn name(&self) -> &'static str {
        "本地 Mixed 入站代理 (HTTP / SOCKS5 实装)"
    }

    fn stage(&self) -> ImplementationStage {
        ImplementationStage::Real
    }

    fn capabilities(&self) -> EngineCapabilities {
        EngineCapabilities {
            tcp: true,
            udp: false,
            process_attribution: false,
            anti_cheat_safe: true,
            zero_drop_on_exit: false,
            requires_admin: false,
            requires_driver: false,
            notes: "零权限零驱动；已实装 HTTP CONNECT / SOCKS5 TCP 双向转发，接入 RuleEngine 与 LoopGuard 无限循环检测；UDP ASSOCIATE 待补充。".to_string(),
        }
    }

    fn status(&self) -> EngineStatus {
        *self.status.read()
    }

    fn start(&self, ctx: Arc<EngineContext>) -> Result<()> {
        let addr = ctx.mixed_listen_addr.clone();
        let (tx, rx) = watch::channel(false);
        *self.shutdown_tx.write() = Some(tx);
        *self.status.write() = EngineStatus::Running;

        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn(async move {
                match TcpListener::bind(&addr).await {
                    Ok(listener) => {
                        tracing::info!(%addr, "Mixed HTTP/SOCKS5 inbound listener active");
                        serve_listener(listener, ctx, rx).await;
                    }
                    Err(err) => {
                        tracing::warn!(%addr, %err, "Mixed inbound failed to bind");
                    }
                }
            });
        }
        Ok(())
    }

    fn stop(&self) -> Result<()> {
        if let Some(tx) = self.shutdown_tx.write().take() {
            let _ = tx.send(true);
        }
        *self.status.write() = EngineStatus::Stopped;
        Ok(())
    }
}

/// Windows WinINET / PAC system proxy mode (zero privileges, works natively with Chrome CIG & Electron).
pub struct SystemProxyPacEngine {
    status: RwLock<EngineStatus>,
    inner: MixedInboundEngine,
}

impl Default for SystemProxyPacEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl SystemProxyPacEngine {
    pub fn new() -> Self {
        Self {
            status: RwLock::new(EngineStatus::Stopped),
            inner: MixedInboundEngine::new(),
        }
    }
}

impl TrafficEngine for SystemProxyPacEngine {
    fn mode(&self) -> EngineMode {
        EngineMode::SystemProxyPac
    }

    fn name(&self) -> &'static str {
        "系统代理 + PAC 自动脚本 (WinINET 零权限)"
    }

    fn stage(&self) -> ImplementationStage {
        ImplementationStage::Experimental
    }

    fn capabilities(&self) -> EngineCapabilities {
        EngineCapabilities {
            tcp: true,
            udp: false,
            process_attribution: false,
            anti_cheat_safe: true,
            zero_drop_on_exit: false,
            requires_admin: false,
            requires_driver: false,
            notes: "底层复用 MixedInbound 真实转发；系统级 WinINET 注册表/PAC 自动注入将在后续版本补全，当前需手动指向本地端口。".to_string(),
        }
    }

    fn status(&self) -> EngineStatus {
        *self.status.read()
    }

    fn start(&self, ctx: Arc<EngineContext>) -> Result<()> {
        self.inner.start(ctx)?;
        *self.status.write() = EngineStatus::Running;
        Ok(())
    }

    fn stop(&self) -> Result<()> {
        self.inner.stop()?;
        *self.status.write() = EngineStatus::Stopped;
        Ok(())
    }
}

/// Accepts and relays connections on `listener` until `rx` signals shutdown.
pub async fn serve_listener(
    listener: TcpListener,
    ctx: Arc<EngineContext>,
    mut rx: watch::Receiver<bool>,
) {
    loop {
        tokio::select! {
            _ = rx.changed() => break,
            accept_res = listener.accept() => {
                if let Ok((stream, peer)) = accept_res {
                    let flow_ctx = Arc::clone(&ctx);
                    tokio::spawn(async move {
                        if let Err(err) = handle_mixed_client(stream, peer, flow_ctx).await {
                            tracing::debug!(%peer, %err, "Mixed relay closed");
                        }
                    });
                }
            }
        }
    }
}

async fn handle_mixed_client(
    mut client: TcpStream,
    peer: SocketAddr,
    ctx: Arc<EngineContext>,
) -> Result<()> {
    let conn_start = Instant::now();
    let mut peek_buf = [0u8; 1];
    if client.peek(&mut peek_buf).await? == 0 {
        return Ok(());
    }

    let (target_host, target_port, pending_http_reply) = if peek_buf[0] == 0x05 {
        negotiate_socks5(&mut client).await?
    } else {
        negotiate_http_connect(&mut client).await?
    };

    let dst_ip = target_host.parse::<IpAddr>().ok();
    let is_ipv6 = dst_ip.map(|ip| ip.is_ipv6()).unwrap_or(false);
    let conn_id = NEXT_CONN_ID.fetch_add(1, Ordering::Relaxed);
    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64;

    let protection = ctx.protection.load();
    let dns_cfg = ctx.dns_cfg.load();

    // 1. Infinite connection loop detection (self-listen port & burst storm guard)
    if let Some(loop_reason) = ctx.loop_guard.check_connection_loop(
        &target_host,
        target_port,
        &ctx.mixed_listen_addr,
        &protection.loop_detection,
    ) {
        if !pending_http_reply {
            let _ = client
                .write_all(&[0x05, 0x02, 0x00, 0x01, 0, 0, 0, 0, 0, 0])
                .await;
        }
        ctx.telemetry.record_connection(
            ConnectionRecord {
                id: conn_id,
                timestamp_ms: now_ms,
                pid: 0,
                process_name: "mixed-client".to_string(),
                process_path: String::new(),
                protocol: TransportProtocol::Tcp,
                is_ipv6,
                src_addr: peer.to_string(),
                dst_host: target_host,
                dst_ip,
                dst_port: target_port,
                rule_name: "无限连接循环检测".to_string(),
                action_label: format!("环回阻断 ({loop_reason})"),
                engine_used: EngineMode::MixedInbound,
                nic_name: "LoopGuard".to_string(),
                up_bytes: 0,
                down_bytes: 0,
                rtt_ms: 0,
                lifetime_ms: conn_start.elapsed().as_millis() as u64,
                state: ConnectionState::Blocked,
            },
            0,
        );
        return Ok(());
    }

    // 2. DNS/Flow loop guard inspection (multicast bypass / FakeIP passthrough)
    let loop_decision = ctx.loop_guard.inspect_flow(
        0,
        "mixed-client",
        dst_ip,
        target_port,
        TransportProtocol::Tcp,
        &dns_cfg,
    );

    if matches!(loop_decision, LoopCheckDecision::BypassLanMulticast) {
        return Ok(());
    }

    // 3. Rule evaluation
    let outcome = ctx.rules.evaluate(&FlowQuery {
        process_name: "mixed-client",
        process_path: "",
        dst_domain: if dst_ip.is_none() {
            Some(target_host.as_str())
        } else {
            None
        },
        dst_ip,
        dst_port: target_port,
        protocol: TransportProtocol::Tcp,
    });

    // 4. IPv6 leak protection when proxy is IPv4-only
    let block_ipv6_leak = is_ipv6
        && protection.dns_ip_leak_protection
        && dns_cfg.ipv6_policy == Ipv6LeakPolicy::BlockIpv6WhenProxyIsV4
        && matches!(outcome.action, RuleAction::Proxy(_));

    if matches!(outcome.action, RuleAction::Block) || block_ipv6_leak {
        if !pending_http_reply {
            let _ = client
                .write_all(&[0x05, 0x02, 0x00, 0x01, 0, 0, 0, 0, 0, 0])
                .await;
        }
        ctx.telemetry.record_connection(
            ConnectionRecord {
                id: conn_id,
                timestamp_ms: now_ms,
                pid: 0,
                process_name: "mixed-client".to_string(),
                process_path: String::new(),
                protocol: TransportProtocol::Tcp,
                is_ipv6,
                src_addr: peer.to_string(),
                dst_host: target_host,
                dst_ip,
                dst_port: target_port,
                rule_name: if block_ipv6_leak {
                    "IPv6 防泄漏拦截".to_string()
                } else {
                    outcome.rule_name
                },
                action_label: "阻断 (DROP)".to_string(),
                engine_used: EngineMode::MixedInbound,
                nic_name: "Loopback".to_string(),
                up_bytes: 0,
                down_bytes: 0,
                rtt_ms: 0,
                lifetime_ms: conn_start.elapsed().as_millis() as u64,
                state: ConnectionState::Blocked,
            },
            outcome.eval_ns,
        );
        return Ok(());
    }

    let dial_start = Instant::now();
    let mut outbound = match &outcome.action {
        RuleAction::Proxy(proxy_id) => {
            if let Some(node) = ctx.rules.lookup_proxy(proxy_id) {
                dial_via_proxy(&node.host, node.port, node.protocol, &target_host, target_port)
                    .await?
            } else {
                TcpStream::connect((target_host.as_str(), target_port)).await?
            }
        }
        _ => TcpStream::connect((target_host.as_str(), target_port)).await?,
    };
    let rtt_ms = dial_start.elapsed().as_millis() as u32;

    if pending_http_reply {
        client
            .write_all(b"HTTP/1.1 200 Connection Established\r\nProxy-Agent: ProxyFiterGUI\r\n\r\n")
            .await?;
    } else {
        client
            .write_all(&[0x05, 0x00, 0x00, 0x01, 0, 0, 0, 0, 0, 0])
            .await?;
    }

    let (up_bytes, down_bytes) = tokio::io::copy_bidirectional(&mut client, &mut outbound).await?;
    let lifetime_ms = conn_start.elapsed().as_millis() as u64;
    ctx.telemetry.add_live_bytes(up_bytes, down_bytes);

    let is_direct = matches!(
        outcome.action,
        RuleAction::Direct | RuleAction::DirectNic(_)
    );
    if !is_direct || protection.handle_direct_connections {
        ctx.telemetry.record_connection(
            ConnectionRecord {
                id: conn_id,
                timestamp_ms: now_ms,
                pid: 0,
                process_name: "mixed-client".to_string(),
                process_path: String::new(),
                protocol: TransportProtocol::Tcp,
                is_ipv6,
                src_addr: peer.to_string(),
                dst_host: target_host,
                dst_ip,
                dst_port: target_port,
                rule_name: outcome.rule_name,
                action_label: outcome.action.summary(),
                engine_used: EngineMode::MixedInbound,
                nic_name: "System".to_string(),
                up_bytes,
                down_bytes,
                rtt_ms,
                lifetime_ms,
                state: ConnectionState::Closed,
            },
            outcome.eval_ns,
        );
    }
    Ok(())
}

async fn negotiate_socks5(stream: &mut TcpStream) -> Result<(String, u16, bool)> {
    let mut head = [0u8; 2];
    stream.read_exact(&mut head).await?;
    let n_methods = head[1] as usize;
    let mut methods = vec![0u8; n_methods];
    stream.read_exact(&mut methods).await?;
    stream.write_all(&[0x05, 0x00]).await?;

    let mut req = [0u8; 4];
    stream.read_exact(&mut req).await?;
    if req[1] != 0x01 {
        anyhow::bail!("Unsupported SOCKS5 cmd {}", req[1]);
    }
    let host = match req[3] {
        0x01 => {
            let mut b = [0u8; 4];
            stream.read_exact(&mut b).await?;
            Ipv4Addr::from(b).to_string()
        }
        0x03 => {
            let mut len = [0u8; 1];
            stream.read_exact(&mut len).await?;
            let mut dom = vec![0u8; len[0] as usize];
            stream.read_exact(&mut dom).await?;
            String::from_utf8_lossy(&dom).into_owned()
        }
        0x04 => {
            let mut b = [0u8; 16];
            stream.read_exact(&mut b).await?;
            Ipv6Addr::from(b).to_string()
        }
        other => anyhow::bail!("Unsupported SOCKS5 atyp {other}"),
    };
    let mut port_buf = [0u8; 2];
    stream.read_exact(&mut port_buf).await?;
    let port = u16::from_be_bytes(port_buf);
    Ok((host, port, false))
}

async fn negotiate_http_connect(stream: &mut TcpStream) -> Result<(String, u16, bool)> {
    let mut buf = vec![0u8; 4096];
    let n = stream.read(&mut buf).await?;
    let req_str = String::from_utf8_lossy(&buf[..n]);
    let first_line = req_str.lines().next().unwrap_or_default();
    let mut parts = first_line.split_whitespace();
    let method = parts.next().unwrap_or_default();
    let target = parts.next().unwrap_or_default();
    if !method.eq_ignore_ascii_case("CONNECT") {
        anyhow::bail!("Mixed inbound currently expects CONNECT or SOCKS5, got {method}");
    }
    let (host, port_str) = target
        .rsplit_once(':')
        .ok_or_else(|| anyhow::anyhow!("Invalid CONNECT target: {target}"))?;
    let host = host.trim_matches(['[', ']']).to_string();
    let port = port_str.parse::<u16>()?;
    Ok((host, port, true))
}

async fn dial_via_proxy(
    proxy_host: &str,
    proxy_port: u16,
    protocol: ProxyProtocol,
    target_host: &str,
    target_port: u16,
) -> Result<TcpStream> {
    let mut stream = TcpStream::connect((proxy_host, proxy_port)).await?;
    match protocol {
        ProxyProtocol::Socks5 | ProxyProtocol::Shadowsocks => {
            stream.write_all(&[0x05, 0x01, 0x00]).await?;
            let mut auth_resp = [0u8; 2];
            stream.read_exact(&mut auth_resp).await?;
            let host_bytes = target_host.as_bytes();
            let mut req = Vec::with_capacity(7 + host_bytes.len());
            req.extend_from_slice(&[0x05, 0x01, 0x00, 0x03, host_bytes.len() as u8]);
            req.extend_from_slice(host_bytes);
            req.extend_from_slice(&target_port.to_be_bytes());
            stream.write_all(&req).await?;
            let mut resp = [0u8; 10];
            stream.read_exact(&mut resp).await?;
            if resp[1] != 0x00 {
                anyhow::bail!("Upstream SOCKS5 connect failed with code {}", resp[1]);
            }
            Ok(stream)
        }
        ProxyProtocol::Http | ProxyProtocol::Https | ProxyProtocol::Socks4a => {
            let req = format!(
                "CONNECT {target_host}:{target_port} HTTP/1.1\r\nHost: {target_host}:{target_port}\r\n\r\n"
            );
            stream.write_all(req.as_bytes()).await?;
            let mut buf = [0u8; 1024];
            let n = stream.read(&mut buf).await?;
            let head = String::from_utf8_lossy(&buf[..n]);
            if !head.contains("200") {
                anyhow::bail!(
                    "Upstream HTTP CONNECT failed: {}",
                    head.lines().next().unwrap_or("")
                );
            }
            Ok(stream)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::LoopGuard;
    use arc_swap::ArcSwap;
    use proxyfiter_core::{
        AdvancedProtectionConfig, DnsAndLeakConfig, RoutingRule, RuleEngine, TelemetryStore,
    };

    fn make_test_ctx(listen_addr: String, rules: Vec<RoutingRule>) -> Arc<EngineContext> {
        Arc::new(EngineContext {
            rules: Arc::new(RuleEngine::new(rules, vec![], RuleAction::Direct)),
            telemetry: Arc::new(TelemetryStore::new()),
            loop_guard: Arc::new(LoopGuard::new()),
            dns_cfg: Arc::new(ArcSwap::from_pointee(DnsAndLeakConfig::default())),
            protection: Arc::new(ArcSwap::from_pointee(AdvancedProtectionConfig::default())),
            mixed_listen_addr: listen_addr,
            tun_name: "test-tun".to_string(),
            tun_mtu: 1500,
        })
    }

    #[tokio::test]
    async fn test_mixed_http_connect_real_relay_and_telemetry() {
        // 1. Start local TCP echo server
        let echo_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let echo_addr = echo_listener.local_addr().unwrap();
        tokio::spawn(async move {
            if let Ok((mut s, _)) = echo_listener.accept().await {
                let mut buf = [0u8; 128];
                if let Ok(n) = s.read(&mut buf).await {
                    let _ = s.write_all(&buf[..n]).await;
                }
            }
        });

        // 2. Start MixedInbound listener on ephemeral port
        let mixed_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mixed_addr = mixed_listener.local_addr().unwrap();
        let ctx = make_test_ctx(mixed_addr.to_string(), vec![]);
        let (tx, rx) = watch::channel(false);
        let serve_ctx = Arc::clone(&ctx);
        tokio::spawn(async move {
            serve_listener(mixed_listener, serve_ctx, rx).await;
        });

        // 3. Connect via HTTP CONNECT and exchange real payload
        let mut client = TcpStream::connect(mixed_addr).await.unwrap();
        let req = format!(
            "CONNECT 127.0.0.1:{} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\n\r\n",
            echo_addr.port(),
            echo_addr.port()
        );
        client.write_all(req.as_bytes()).await.unwrap();

        let mut resp_buf = [0u8; 256];
        let n = client.read(&mut resp_buf).await.unwrap();
        let resp_head = String::from_utf8_lossy(&resp_buf[..n]);
        assert!(resp_head.contains("200 Connection Established"));

        client.write_all(b"hello-proxyfiter").await.unwrap();
        let mut echo_buf = [0u8; 64];
        let en = client.read(&mut echo_buf).await.unwrap();
        assert_eq!(&echo_buf[..en], b"hello-proxyfiter");
        drop(client);
        tokio::time::sleep(std::time::Duration::from_millis(40)).await;
        let _ = tx.send(true);

        let snap = ctx.telemetry.snapshot(10);
        assert!(snap.total_up_bytes >= 16);
        assert!(snap.total_down_bytes >= 16);
        assert!(
            snap.recent_connections
                .iter()
                .any(|c| c.dst_port == echo_addr.port() && c.state == ConnectionState::Closed)
        );
    }

    #[tokio::test]
    async fn test_mixed_blocks_rule_and_self_loop() {
        let mixed_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mixed_addr = mixed_listener.local_addr().unwrap();

        let block_rule = RoutingRule {
            id: "block-9999".to_string(),
            name: "测试阻断规则".to_string(),
            enabled: true,
            priority: 999,
            processes: vec![],
            domains: vec!["blocked.example.invalid".to_string()],
            cidrs: vec![],
            ports: vec![],
            protocol: TransportProtocol::Any,
            preferred_engine: None,
            action: RuleAction::Block,
            anti_cheat_safe: true,
            hit_count: 0,
        };
        let ctx = make_test_ctx(mixed_addr.to_string(), vec![block_rule]);
        let (tx, rx) = watch::channel(false);
        let serve_ctx = Arc::clone(&ctx);
        tokio::spawn(async move {
            serve_listener(mixed_listener, serve_ctx, rx).await;
        });

        // Case A: Self-listen-port infinite loop prevention
        let mut c1 = TcpStream::connect(mixed_addr).await.unwrap();
        let loop_req = format!(
            "CONNECT 127.0.0.1:{} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\n\r\n",
            mixed_addr.port(),
            mixed_addr.port()
        );
        c1.write_all(loop_req.as_bytes()).await.unwrap();
        let mut b1 = [0u8; 64];
        let n1 = c1.read(&mut b1).await.unwrap();
        assert_eq!(n1, 0);

        // Case B: RuleAction::Block
        let mut c2 = TcpStream::connect(mixed_addr).await.unwrap();
        let block_req =
            "CONNECT blocked.example.invalid:443 HTTP/1.1\r\nHost: blocked.example.invalid:443\r\n\r\n";
        c2.write_all(block_req.as_bytes()).await.unwrap();
        let mut b2 = [0u8; 64];
        let n2 = c2.read(&mut b2).await.unwrap();
        assert_eq!(n2, 0);

        tokio::time::sleep(std::time::Duration::from_millis(40)).await;
        let _ = tx.send(true);

        assert!(ctx.loop_guard.prevented_loops() >= 1);
        let snap = ctx.telemetry.snapshot(10);
        let blocked_count = snap
            .recent_connections
            .iter()
            .filter(|c| c.state == ConnectionState::Blocked)
            .count();
        assert_eq!(blocked_count, 2);
    }
}
