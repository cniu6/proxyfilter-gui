//! Hands a diverted UDP flow to the data plane shared with the other engines.

use super::nat::DivertedFlow;
use crate::transparent::Relay;
use crate::tun::stack::build_record_for_target;
use crate::tun::upstream::UpstreamTarget;
use crate::EngineContext;
use proxyfilter_core::{
    MatchOutcome, MemLogCategory, MemLogLevel, RuleAction, TransportProtocol, UpstreamRoute,
};
use std::sync::Arc;

impl DivertedFlow {
    /// Open the flow's record and describe where its datagrams go. `None`
    /// after recording a refusal: the chosen node cannot carry UDP, and the
    /// flow must not leave by another route instead.
    pub(super) fn udp_target(
        self,
        ctx: &Arc<EngineContext>,
        relay: Relay,
    ) -> Option<UpstreamTarget> {
        let node = match &self.action {
            RuleAction::Proxy(id) => ctx
                .rules
                .snapshot()
                .lookup_route_for(id, TransportProtocol::Udp),
            _ => None,
        };
        let nic = match &self.action {
            RuleAction::DirectNic(id) => Some(id.clone()),
            _ => self
                .via_nic
                .clone()
                .or_else(|| node.as_ref().and_then(|n| n.entry().bind_nic_id.clone())),
        };
        let outcome = MatchOutcome {
            rule_id: self.rule_id,
            rule_name: self.rule_name,
            rule_source: self.rule_source,
            action: self.action,
            via_nic: self.via_nic,
            nic_missing_policy: self.nic_missing_policy,
            eval_ns: 0,
        };
        let mut record = build_record_for_target(
            relay.mode,
            relay.unknown_name,
            self.pid,
            &self.process_name,
            &self.process_path,
            TransportProtocol::Udp,
            self.orig_src,
            self.host.as_deref(),
            self.orig_dst,
            &outcome,
            nic.as_deref(),
        );
        record.dst_ip = Some(self.orig_dst.ip());
        record.is_ipv6 = self.orig_dst.is_ipv6();
        let flow = ctx.telemetry.begin_flow(
            record,
            0,
            &outcome.action,
            ctx.protection.load().handle_direct_connections,
        );
        // A DNS question behind a node without UDP is asked over TCP by `run_udp`.
        if matches!(outcome.action, RuleAction::Proxy(_))
            && self.orig_dst.port() != 53
            && !node.as_ref().is_some_and(UpstreamRoute::carries_udp)
        {
            flow.block();
            let mode = relay.mode.short_name();
            let key = format!("udp-proxy-rejected:{mode}:{}", self.process_name);
            ctx.telemetry.mem_logs().push_sampled_within(
                MemLogLevel::Warn,
                MemLogCategory::Bypass,
                key,
                &self.process_name,
                format!(
                    "{mode} UDP proxy rejected -> {} (requires SOCKS5/Shadowsocks UDP)",
                    self.orig_dst
                ),
                crate::failure::BURST_LOG_WINDOW_MS,
            );
            return None;
        }
        Some(UpstreamTarget {
            forwarded: None,
            ctx: Arc::clone(ctx),
            dst: self.orig_dst,
            domain: self.host.filter(|_| self.named),
            named: self.named,
            pid: self.pid,
            process_name: self.process_name,
            process_path: self.process_path,
            action: outcome.action,
            node,
            nic,
            nic_missing_policy: outcome.nic_missing_policy,
            guard: relay.guard,
            flow,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tun::device::OutboundGuard;
    use crate::tun::upstream::{run_udp, UdpReply};
    use proxyfilter_core::{EngineMode, NicMissingPolicy, ProxyNode, ProxyProtocol, RuleSource};
    use std::net::SocketAddr;
    use std::time::{Duration, Instant};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::{TcpListener, UdpSocket};
    use tokio::sync::mpsc;

    const RELAY: Relay = Relay {
        mode: EngineMode::WinDivert,
        unknown_name: "windivert",
        guard: OutboundGuard::None,
    };

    fn flow(dst: SocketAddr, host: Option<&str>, named: bool) -> DivertedFlow {
        DivertedFlow {
            orig_src: "10.0.0.2:5000".parse().unwrap(),
            orig_dst: dst,
            host: host.map(str::to_owned),
            named,
            is_quic: false,
            pid: 7,
            process_name: "app.exe".into(),
            process_path: String::new(),
            rule_id: "r".into(),
            rule_name: "r".into(),
            rule_source: RuleSource::User,
            action: RuleAction::Proxy("n".into()),
            via_nic: None,
            nic_missing_policy: NicMissingPolicy::Block,
            created_at: Instant::now(),
        }
    }

    fn ctx(port: u16, supports_udp: bool) -> Arc<EngineContext> {
        let ctx = crate::transparent::tests::ctx(RuleAction::Direct);
        let node = ProxyNode {
            ipsec_psk: None,
            id: "n".into(),
            name: "n".into(),
            host: "127.0.0.1".into(),
            port,
            protocol: ProxyProtocol::Socks5,
            supports_udp,
            username: None,
            password: None,
            cipher: None,
            tls_skip_verify: false,
            tls_fragment: false,
            bind_nic_id: None,
            dns: Vec::new(),
            latency_ms: None,
            healthy: true,
            tags: vec![],
        };
        ctx.rules
            .hot_reload(Vec::new(), vec![node], RuleAction::Direct);
        ctx
    }

    /// Answers one UDP ASSOCIATE and echoes datagrams with their own header.
    /// Yields the header of the first datagram.
    async fn socks_udp(listener: TcpListener) -> Vec<u8> {
        let (mut ctl, _) = listener.accept().await.unwrap();
        let mut head = [0u8; 3];
        ctl.read_exact(&mut head).await.unwrap();
        ctl.write_all(&[5, 0]).await.unwrap();
        let mut request = [0u8; 10];
        ctl.read_exact(&mut request).await.unwrap();
        let udp = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let [hi, lo] = udp.local_addr().unwrap().port().to_be_bytes();
        ctl.write_all(&[5, 0, 0, 1, 127, 0, 0, 1, hi, lo])
            .await
            .unwrap();
        let mut buf = [0u8; 2048];
        let (n, from) = udp.recv_from(&mut buf).await.unwrap();
        udp.send_to(&buf[..n], from).await.unwrap();
        tokio::time::sleep(Duration::from_millis(200)).await;
        buf[..n].to_vec()
    }

    async fn sent_to_proxy(host: Option<&str>, named: bool) -> Vec<u8> {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let ctx = ctx(listener.local_addr().unwrap().port(), true);
        let proxy = tokio::spawn(socks_udp(listener));
        let flow = flow("198.51.100.7:443".parse().unwrap(), host, named);
        let src = flow.orig_src;
        let target = flow.udp_target(&ctx, RELAY).unwrap();
        let (tx, rx) = mpsc::channel(4);
        let (reply_tx, mut replies) = mpsc::channel(4);
        tx.send(b"hello".to_vec()).await.unwrap();
        let idle = Duration::from_secs(5);
        let relay = tokio::spawn(run_udp(target, src, idle, rx, UdpReply::Payload(reply_tx)));
        let back = tokio::time::timeout(Duration::from_secs(5), replies.recv()).await;
        assert_eq!(back.unwrap().unwrap(), b"hello");
        drop(tx);
        relay.await.unwrap();
        proxy.await.unwrap()
    }

    #[tokio::test]
    async fn a_name_that_decided_the_route_is_what_the_proxy_gets() {
        let by_name = sent_to_proxy(Some("video.example"), true).await;
        let want = [&[0, 0, 0, 3, 13][..], b"video.example", &[1, 187], b"hello"].concat();
        assert_eq!(by_name, want);

        // A name that merely was seen does not replace the app's own address.
        let by_address = sent_to_proxy(Some("video.example"), false).await;
        let want = [&[0, 0, 0, 1, 198, 51, 100, 7, 1, 187][..], b"hello"].concat();
        assert_eq!(by_address, want);
    }

    #[tokio::test]
    async fn a_node_on_our_own_listener_fails_instead_of_looping() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let ctx = ctx(listener.local_addr().unwrap().port(), true);
        ctx.loop_guard
            .register_listener(listener.local_addr().unwrap());
        let flow = flow("198.51.100.7:443".parse().unwrap(), None, false);
        let src = flow.orig_src;
        let target = flow.udp_target(&ctx, RELAY).unwrap();
        let (_tx, rx) = mpsc::channel(4);
        let (reply_tx, _replies) = mpsc::channel(4);
        let idle = Duration::from_secs(5);
        run_udp(target, src, idle, rx, UdpReply::Payload(reply_tx)).await;
        assert_eq!(ctx.telemetry.snapshot(0).error_connections, 1);
        let dialed = tokio::time::timeout(Duration::from_millis(50), listener.accept()).await;
        assert!(dialed.is_err(), "the relay must not dial itself");
    }

    #[tokio::test]
    async fn a_node_without_udp_blocks_instead_of_going_direct() {
        let ctx = ctx(9, false);
        let flow = flow("198.51.100.7:443".parse().unwrap(), None, false);
        assert!(flow.udp_target(&ctx, RELAY).is_none());
        assert_eq!(ctx.telemetry.snapshot(0).blocked_connections, 1);
    }

    #[tokio::test]
    async fn the_engine_relay_takes_every_hop_of_a_chain() {
        let (ctx, counts) = crate::udp_chain::tests::chain_ctx().await;
        let echo = crate::udp_chain::tests::echo().await;
        let mut flow = flow(echo, None, false);
        flow.action = RuleAction::Proxy("ch".into());
        let src = flow.orig_src;
        let target = flow.udp_target(&ctx, RELAY).unwrap();
        let (tx, rx) = mpsc::channel(4);
        let (reply_tx, mut replies) = mpsc::channel(4);
        tx.send(b"hello".to_vec()).await.unwrap();
        let idle = Duration::from_secs(5);
        let relay = tokio::spawn(run_udp(target, src, idle, rx, UdpReply::Payload(reply_tx)));
        let back = tokio::time::timeout(Duration::from_secs(5), replies.recv()).await;
        assert_eq!(back.unwrap().unwrap(), b"hello");
        drop(tx);
        relay.await.unwrap();
        for count in counts {
            assert_eq!(count.load(std::sync::atomic::Ordering::SeqCst), 1);
        }
    }
}
