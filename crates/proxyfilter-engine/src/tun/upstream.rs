//! Outbound TCP and UDP relay workers for the Layer-3 TUN stack.

use super::device::{OutboundGuard, Waker};
use super::stack::{build_frag_needed, build_udp_packet, effective_udp_mtu_with_physical};
use crate::mixed::udp::wire;
use crate::nic::{
    bind_udp_interface_or_fallback, connect_tcp_interface, resolve_interface, MEMBER_TIMEOUT,
};
use crate::sniff::NameProbe;
use crate::udp_chain::UdpChain;
use crate::upstream::{shadowsocks, socks5, Credentials, UpstreamStream};
use crate::{EngineContext, OutboundFiveTuple};
use anyhow::{bail, ensure, Context, Result};
use proxyfilter_core::telemetry::FlowGuard;
use proxyfilter_core::{
    DnsUpstream, FlowQuery, MemLogCategory, MemLogLevel, NicMissingPolicy, ProxyNode,
    ProxyProtocol, RuleAction, TransportProtocol, UpstreamRoute,
};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpSocket, TcpStream, UdpSocket};
use tokio::sync::mpsc;

pub(super) const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);

static DROPPED_UDP_REPLIES: AtomicU64 = AtomicU64::new(0);

/// Number of TUN UDP replies dropped because `build_udp_packet` could not frame them.
#[cfg_attr(not(test), allow(dead_code))]
pub(super) fn dropped_udp_reply_count() -> u64 {
    DROPPED_UDP_REPLIES.load(Ordering::Relaxed)
}

pub(crate) struct UpstreamTarget {
    pub ctx: Arc<EngineContext>,
    pub dst: SocketAddr,
    pub domain: Option<String>,
    /// `domain` was read from the app's first bytes and a proxy should connect
    /// to it, although `dst` is a real address.
    pub named: bool,
    pub pid: u32,
    pub process_name: String,
    pub process_path: String,
    pub action: RuleAction,
    /// Upstream path for a proxied flow: one node, or every hop of a chain.
    pub node: Option<UpstreamRoute>,
    pub nic: Option<String>,
    pub nic_missing_policy: NicMissingPolicy,
    pub guard: OutboundGuard,
    pub flow: FlowGuard,
}

fn direct_ip_allowed_by_rules(
    req: &UpstreamTarget,
    addr: SocketAddr,
    protocol: TransportProtocol,
) -> bool {
    direct_ip_allowed_for(
        &req.ctx,
        &req.action,
        &req.process_name,
        &req.process_path,
        req.domain.as_deref(),
        addr,
        protocol,
    )
}

/// Check whether a resolved direct IP still matches the flow's direct action
/// without advancing counters or load-balance cursors.
pub(super) fn direct_ip_allowed_for(
    ctx: &EngineContext,
    action: &RuleAction,
    process_name: &str,
    process_path: &str,
    domain: Option<&str>,
    addr: SocketAddr,
    protocol: TransportProtocol,
) -> bool {
    let snapshot = ctx.rules.snapshot();
    let outcome = snapshot.preview(&FlowQuery {
        process_name,
        process_path,
        dst_domain: domain,
        dst_ip: Some(addr.ip().to_canonical()),
        dst_port: addr.port(),
        protocol,
    });
    match (action, &outcome.action) {
        (RuleAction::Direct, RuleAction::Direct) => true,
        (RuleAction::DirectNic(want), RuleAction::DirectNic(got)) => want == got,
        _ => false,
    }
}

pub(super) fn canonical(addr: SocketAddr) -> SocketAddr {
    SocketAddr::new(addr.ip().to_canonical(), addr.port())
}

pub(super) fn strip_brackets(host: &str) -> &str {
    host.strip_prefix('[')
        .and_then(|h| h.strip_suffix(']'))
        .unwrap_or(host)
}

/// Apply `OutboundGuard` unless an explicit NIC already pins this platform's interface option.
pub(super) fn should_apply_guard(guard: OutboundGuard, has_explicit_nic: bool) -> bool {
    !has_explicit_nic || guard.applies_with_explicit_nic()
}

pub(super) fn ensure_no_upstream_loop(
    ctx: &EngineContext,
    dst: SocketAddr,
    hop: SocketAddr,
) -> Result<()> {
    let dst_ip = dst.ip().to_string();
    ensure_no_upstream_loop_host(ctx, &dst_ip, dst.port(), hop)
}

pub(super) fn ensure_no_upstream_loop_host(
    ctx: &EngineContext,
    dst_host: &str,
    dst_port: u16,
    hop: SocketAddr,
) -> Result<()> {
    let hop_ip = hop.ip().to_string();
    ensure!(
        !ctx.loop_guard.targets_listener(&hop_ip, hop.port()),
        "TUN 上游指向本地代理端口"
    );
    ensure!(
        ctx.loop_guard
            .check_upstream_loop(dst_host, dst_port, &hop_ip, hop.port())
            .is_none(),
        "TUN 上游代理地址回环"
    );
    Ok(())
}

/// The IPv6 leak guard Mixed applies: with it on, an IPv6 destination is not
/// sent through a proxy reached over IPv4.
pub(super) fn ensure_ipv6_guard(
    ctx: &EngineContext,
    dst: SocketAddr,
    hop: SocketAddr,
) -> Result<()> {
    let protection = ctx.protection.load();
    let dns = ctx.dns_cfg.load();
    let guarded = protection.dns_ip_leak_protection
        && dns.ipv6_policy == proxyfilter_core::Ipv6LeakPolicy::BlockIpv6WhenProxyIsV4;
    ensure!(
        !(guarded && dst.ip().to_canonical().is_ipv6() && hop.ip().to_canonical().is_ipv4()),
        "IPv6 目标不经 IPv4 代理（IPv6 防泄漏）"
    );
    Ok(())
}

/// Relay one TUN connection. `head` holds bytes already taken from
/// `to_upstream`. `reset` is set before `from_upstream` closes when the app
/// should see a reset instead of a normal close. `wake` runs only when
/// downstream bytes arrive or when `rx_stalled` indicates the stack is blocked
/// on a full upload channel.
pub(super) async fn run_tcp(
    req: UpstreamTarget,
    head: Vec<u8>,
    mut to_upstream: mpsc::Receiver<Vec<u8>>,
    from_upstream: mpsc::Sender<Vec<u8>>,
    reset: &AtomicBool,
    wake: &Waker,
    rx_stalled: &AtomicBool,
) {
    let mut name = NameProbe::new(&req.flow);
    name.stream(&req.flow, &head);
    let start = Instant::now();
    let upstream = tokio::select! {
        biased;
        _ = req.flow.aborted() => {
            reset.store(true, Ordering::Release);
            req.flow.close();
            return;
        }
        res = connect_tcp(&req, canonical(req.dst)) => match res {
            Ok(upstream) => upstream,
            Err(err) => {
                // A failed connection is listed by name too, if its app has spoken.
                while let Ok(chunk) = to_upstream.try_recv() {
                    name.stream(&req.flow, &chunk);
                }
                let proxied = matches!(req.action, RuleAction::Proxy(_));
                req.flow.fail_with(crate::failure::classify(&err, proxied));
                reset.store(true, Ordering::Release);
                return;
            }
        }
    };
    req.flow
        .set_rtt_ms(start.elapsed().as_millis().min(u32::MAX as u128) as u32);
    let (mut reader, mut writer) = upstream.into_split();
    let flow = &req.flow;
    // TCP DNS gets the same per-question checks as Mixed, reloading protection settings live.
    let proxied = matches!(req.action, RuleAction::Proxy(_));
    let mut dns = (req.dst.port() == 53).then(crate::loop_guard::DnsFrames::default);
    let mut blocked_dns = false;
    let up = async {
        let mut batch = Vec::new();
        let mut head = Some(head).filter(|h| !h.is_empty());
        loop {
            let chunk = match head.take() {
                Some(chunk) => chunk,
                None => match to_upstream.recv().await {
                    Some(chunk) => {
                        if rx_stalled.swap(false, Ordering::AcqRel) {
                            wake();
                        }
                        name.stream(flow, &chunk);
                        chunk
                    }
                    None => break,
                },
            };
            if let Some(frames) = dns.as_mut() {
                let protection = req.ctx.protection.load_full();
                let ready = match frames.push(&chunk, &req.ctx.loop_guard, &protection, proxied) {
                    Ok(ready) => ready,
                    Err(reason) => {
                        blocked_dns = true;
                        let proc_label = if req.process_name.is_empty() {
                            "tun"
                        } else {
                            &req.process_name
                        };
                        req.ctx.telemetry.mem_logs().push(
                            proxyfilter_core::MemLogLevel::Warn,
                            proxyfilter_core::MemLogCategory::Bypass,
                            "dns-guard",
                            format!(
                                "Blocked TCP DNS query ({proc_label}) -> {}: {reason:?}",
                                req.dst
                            ),
                        );
                        break;
                    }
                };
                if writer.write_all(&ready).await.is_err() {
                    break;
                }
                flow.add_bytes(ready.len() as u64, 0);
                continue;
            }
            // Fast path: if no second chunk is queued, write `chunk` directly with zero copy;
            // otherwise coalesce consecutive ready chunks up to 64 KiB into one write syscall.
            match to_upstream.try_recv() {
                Err(_) => {
                    if writer.write_all(&chunk).await.is_err() {
                        break;
                    }
                    flow.add_bytes(chunk.len() as u64, 0);
                }
                Ok(second) => {
                    name.stream(flow, &second);
                    batch.clear();
                    batch.reserve(65_536.max(chunk.len() + second.len()));
                    batch.extend_from_slice(&chunk);
                    batch.extend_from_slice(&second);
                    while batch.len() < 65_536 {
                        let Ok(more) = to_upstream.try_recv() else {
                            break;
                        };
                        name.stream(flow, &more);
                        batch.extend_from_slice(&more);
                    }
                    if writer.write_all(&batch).await.is_err() {
                        break;
                    }
                    flow.add_bytes(batch.len() as u64, 0);
                }
            }
        }
        let _ = writer.shutdown().await;
    };
    let down = async {
        let mut buf = vec![0u8; 16_384];
        loop {
            let n = tokio::select! {
                biased;
                _ = from_upstream.closed() => break,
                res = reader.read(&mut buf) => match res {
                    Ok(0) => break,
                    Err(err) => {
                        reset.store(crate::transparent::cut_off(err.kind()), Ordering::Release);
                        break;
                    }
                    Ok(n) => n,
                },
            };
            let was_full = n == buf.len();
            if from_upstream.send(buf[..n].to_vec()).await.is_err() {
                break;
            }
            wake();
            flow.add_bytes(0, n as u64);
            if was_full && buf.len() < 65_536 {
                buf.resize((buf.len() * 2).min(65_536), 0);
            }
        }
        drop(from_upstream);
    };
    let aborted = tokio::select! {
        biased;
        _ = flow.aborted() => {
            reset.store(true, Ordering::Release);
            true
        }
        _ = async { tokio::join!(up, down) } => false,
    };
    if aborted {
        req.flow.close();
    } else if blocked_dns {
        req.flow.block();
    } else if reset.load(Ordering::Acquire) {
        req.flow.end_relay(proxyfilter_core::FailureReason::Reset);
    } else {
        req.flow.close();
    }
}

pub(crate) async fn connect_tcp(req: &UpstreamTarget, dst: SocketAddr) -> Result<UpstreamStream> {
    match &req.action {
        RuleAction::Direct | RuleAction::DirectNic(_) => {
            if let Some(domain) = req.domain.as_deref() {
                let resolved: Vec<SocketAddr> = tokio::time::timeout(
                    CONNECT_TIMEOUT,
                    crate::dns::resolve_direct(strip_brackets(domain), dst.port()),
                )
                .await
                .context("域名解析超时")??
                .into_iter()
                .filter(|addr| {
                    let ip = addr.ip().to_canonical();
                    addr.port() != 0
                        && !ip.is_unspecified()
                        && !ip.is_multicast()
                        && !matches!(ip, IpAddr::V4(v4) if v4.is_broadcast())
                })
                .take(8)
                .collect();
                ensure!(!resolved.is_empty(), "无法解析目标域名");
                let dns = req.ctx.dns_cfg.load_full();
                let mut last_err = None;
                for addr in resolved {
                    let ip_str = addr.ip().to_canonical().to_string();
                    if req.ctx.loop_guard.targets_listener(&ip_str, addr.port()) {
                        last_err = Some(anyhow::anyhow!("目标域名解析至本地代理端口"));
                        continue;
                    }
                    if dns.bypass_lan_multicast
                        && proxyfilter_core::is_multicast_or_link_local(addr.ip())
                    {
                        last_err = Some(anyhow::anyhow!("目标域名解析至非单播地址"));
                        continue;
                    }
                    if !direct_ip_allowed_by_rules(req, addr, TransportProtocol::Tcp) {
                        last_err = Some(anyhow::anyhow!("目标域名解析地址不符合直连规则"));
                        continue;
                    }
                    match dial_raw(
                        &req.ctx,
                        addr,
                        req.nic.as_deref(),
                        req.nic_missing_policy,
                        req.guard,
                    )
                    .await
                    {
                        Ok(stream) => return Ok(UpstreamStream::new(stream)?),
                        Err(err) => last_err = Some(err),
                    }
                }
                return Err(last_err.unwrap_or_else(|| anyhow::anyhow!("无法连接目标域名")));
            }
            let stream = dial_raw(
                &req.ctx,
                dst,
                req.nic.as_deref(),
                req.nic_missing_policy,
                req.guard,
            )
            .await?;
            Ok(UpstreamStream::new(stream)?)
        }
        RuleAction::Proxy(_) => {
            let route = req.node.as_ref().context("缺少代理节点")?;
            crate::chain::check_route(route)?;
            let entry = route.entry();
            let mut hops = resolve_proxy_hops(entry).await?;
            order_hops(&mut hops, req.guard);
            let target_host = req
                .domain
                .as_deref()
                .map(strip_brackets)
                .map(ToOwned::to_owned)
                .unwrap_or_else(|| dst.ip().to_canonical().to_string());
            // Check raw hostnames of every hop before dialing so domain-to-domain
            // upstream self-loops are rejected even when resolved IPs differ.
            ensure!(
                req.ctx
                    .loop_guard
                    .check_upstream_loop(
                        &target_host,
                        dst.port(),
                        crate::chain::bare_host(&entry.host),
                        entry.port,
                    )
                    .is_none(),
                "TUN 上游代理地址回环"
            );
            for later in route.onward() {
                let later_host = crate::chain::bare_host(&later.host);
                ensure!(
                    !req.ctx.loop_guard.targets_listener(later_host, later.port),
                    "TUN 上游指向本地代理端口"
                );
                ensure!(
                    req.ctx
                        .loop_guard
                        .check_upstream_loop(&target_host, dst.port(), later_host, later.port)
                        .is_none(),
                    "TUN 上游代理地址回环"
                );
            }
            if serves_the_node(req, &hops).await {
                return dial_around(req, dst).await;
            }
            if entry.protocol.is_vpn() {
                return connect_through_vpn(req, route, &target_host, dst).await;
            }
            let nic = req.nic.as_deref().or(entry.bind_nic_id.as_deref());
            let mut last_err = None;
            let mut connected = None;
            for hop in hops {
                if let Err(err) =
                    ensure_no_upstream_loop_host(&req.ctx, &target_host, dst.port(), hop)
                {
                    last_err = Some(err);
                    continue;
                }
                // A domain is resolved by the proxy, so no local IPv6 address leaks.
                if req.domain.is_none() {
                    if let Err(err) = ensure_ipv6_guard(&req.ctx, dst, hop) {
                        last_err = Some(err);
                        continue;
                    }
                }
                match dial_raw(&req.ctx, hop, nic, req.nic_missing_policy, req.guard).await {
                    Ok(stream) => {
                        connected = Some((hop, stream));
                        break;
                    }
                    Err(err) => last_err = Some(err),
                }
            }
            let (hop, stream) = connected.ok_or_else(|| {
                last_err.unwrap_or_else(|| anyhow::anyhow!("无法解析代理节点地址"))
            })?;
            for later in route.onward() {
                if let Ok(ip) = crate::chain::bare_host(&later.host).parse::<IpAddr>() {
                    ensure_no_upstream_loop_host(
                        &req.ctx,
                        &target_host,
                        dst.port(),
                        SocketAddr::new(ip, later.port),
                    )?;
                }
            }
            // The exit's own DNS, if it has one, is asked through the route.
            let resolved = crate::dns::resolve_through(&route.exit, &target_host, |host, port| {
                tunnel_to(req, route, host, port)
            })
            .await?;
            let asked_host = resolved.map_or_else(|| target_host.clone(), |ip| ip.to_string());
            // Every hop (TLS, SOCKS, HTTP, Shadowsocks) uses the byte-by-byte bounded
            // handshake (with HOP_TIMEOUT), so server-first payload bytes are never lost.
            let stream = crate::chain::connect_route(
                UpstreamStream::new(stream)?,
                route,
                &asked_host,
                dst.port(),
            )
            .await?;
            // Only the entry hop is dialed from this machine; later hops are
            // reached through it, so the entry is the server to remember.
            req.ctx.loop_guard.record_server(entry, hop.ip());
            Ok(stream)
        }
        _ => bail!("不支持的 TUN 路由动作"),
    }
}

/// The flow through a route that starts at a VPN node.
async fn connect_through_vpn(
    req: &UpstreamTarget,
    route: &UpstreamRoute,
    target_host: &str,
    dst: SocketAddr,
) -> Result<UpstreamStream> {
    let link = crate::vpn::Egress {
        loop_guard: &req.ctx.loop_guard,
        outbound: req.guard,
        nic: req.nic.as_deref(),
        nic_missing_policy: req.nic_missing_policy,
    }
    .open(route, |server| {
        ensure_no_upstream_loop_host(&req.ctx, target_host, dst.port(), server)?;
        // A domain is resolved by the proxy, so no local IPv6 address leaks.
        if req.domain.is_none() {
            ensure_ipv6_guard(&req.ctx, dst, server)?;
        }
        Ok(())
    })
    .await?;
    let resolved = crate::dns::resolve_through(&route.exit, target_host, |host, port| {
        let link = &link;
        async move { link.connect_route(route, &host, port).await }
    })
    .await?;
    let asked_host = resolved.map_or_else(|| target_host.to_owned(), |ip| ip.to_string());
    link.connect_route(route, &asked_host, dst.port()).await
}

/// Whether the program behind this flow serves the local node it would be sent
/// to. Also looks at who serves it, before the node is asked to connect.
async fn serves_the_node(req: &UpstreamTarget, hops: &[SocketAddr]) -> bool {
    serves_the_node_for(&req.ctx, req.pid, &req.process_path, hops).await
}

pub(super) async fn serves_the_node_for(
    ctx: &EngineContext,
    pid: u32,
    process_path: &str,
    hops: &[SocketAddr],
) -> bool {
    let snapshot = ctx.rules.snapshot();
    let dns = ctx.dns_cfg.load_full();
    let mut serves = false;
    for &hop in hops {
        let caller = (pid, process_path);
        serves |= ctx
            .loop_guard
            .before_local_dial(&snapshot, hop, caller)
            .await;
    }
    serves && dns.auto_exempt_proxy_cores
}

/// Connect a core's own flow straight to where it was going. Reached only when
/// the core was not yet known as its flow was decided.
async fn dial_around(req: &UpstreamTarget, dst: SocketAddr) -> Result<UpstreamStream> {
    let target = match req.domain.as_deref() {
        Some(domain) => *crate::dns::resolve_direct(strip_brackets(domain), dst.port())
            .await?
            .first()
            .context("无法解析目标域名")?,
        None => dst,
    };
    req.ctx.telemetry.mem_logs().push(
        proxyfilter_core::MemLogLevel::Info,
        proxyfilter_core::MemLogCategory::Bypass,
        &req.process_name,
        format!(
            "{} serves the local node; connected directly",
            req.process_name
        ),
    );
    let stream = dial_raw(&req.ctx, target, None, req.nic_missing_policy, req.guard).await?;
    Ok(UpstreamStream::new(stream)?)
}

/// A tunnel to `host:port` through `route`, on a connection of its own.
async fn tunnel_to(
    req: &UpstreamTarget,
    route: &UpstreamRoute,
    host: String,
    port: u16,
) -> Result<UpstreamStream> {
    tunnel_to_route(
        &req.ctx,
        req.nic.as_deref(),
        req.nic_missing_policy,
        req.guard,
        route,
        host,
        port,
    )
    .await
}

pub(super) async fn tunnel_to_route(
    ctx: &EngineContext,
    req_nic: Option<&str>,
    nic_missing_policy: NicMissingPolicy,
    guard: OutboundGuard,
    route: &UpstreamRoute,
    host: String,
    port: u16,
) -> Result<UpstreamStream> {
    let entry = route.entry();
    if entry.protocol.is_vpn() {
        let egress = crate::vpn::Egress {
            loop_guard: &ctx.loop_guard,
            outbound: guard,
            nic: req_nic,
            nic_missing_policy,
        };
        let link = egress
            .open(route, |server| {
                ensure_no_upstream_loop_host(ctx, &host, port, server)
            })
            .await?;
        return link.connect_route(route, &host, port).await;
    }
    let nic = req_nic.or(entry.bind_nic_id.as_deref());
    let mut last_err = None;
    let mut hops = resolve_proxy_hops(entry).await?;
    order_hops(&mut hops, guard);
    for hop in hops {
        ensure_no_upstream_loop_host(ctx, &host, port, hop)?;
        match dial_raw(ctx, hop, nic, nic_missing_policy, guard).await {
            Ok(stream) => {
                let stream = UpstreamStream::new(stream)?;
                return crate::chain::connect_route(stream, route, &host, port).await;
            }
            Err(err) => last_err = Some(err),
        }
    }
    Err(last_err.unwrap_or_else(|| anyhow::anyhow!("无法解析代理节点地址")))
}

pub(super) async fn resolve_proxy_hops(proxy: &ProxyNode) -> Result<Vec<SocketAddr>> {
    let mut hops: Vec<SocketAddr> =
        crate::dns::resolve_node(proxy, strip_brackets(&proxy.host), proxy.port)
            .await?
            .into_iter()
            .map(canonical)
            .collect();
    ensure!(!hops.is_empty(), "无法解析代理节点地址");
    // Prefer IPv6 addresses before IPv4 when dual-stack proxies return both.
    hops.sort_by_key(|a| a.is_ipv4());
    Ok(hops)
}

/// Return `true` when `guard` pins to a physical IPv4 interface with no
/// physical IPv6 default route available.
pub(super) fn lacks_physical_v6(guard: OutboundGuard) -> bool {
    matches!(
        guard,
        OutboundGuard::WindowsUnicastIf { v6: None, .. }
            | OutboundGuard::MacBoundInterfaces { v6: None, .. }
    )
}

/// Filter a resolved FakeIP direct destination candidate by the application's
/// address family and physical IPv6 egress availability.
pub(super) fn direct_fake_candidate_allowed(
    addr: SocketAddr,
    app_is_v4: bool,
    guard: OutboundGuard,
) -> bool {
    let ip = addr.ip();
    addr.is_ipv4() == app_is_v4
        && addr.port() != 0
        && !ip.is_unspecified()
        && !ip.is_multicast()
        && !matches!(ip, IpAddr::V4(v4) if v4.is_broadcast())
        && (addr.is_ipv4() || ip.is_loopback() || !lacks_physical_v6(guard))
}

/// When `guard` lacks physical IPv6 egress (`v6: None`), drop non-loopback IPv6
/// hops if any IPv4 hop exists and order IPv4 ahead of IPv6 for all TCP and UDP
/// proxy protocols (SOCKS5, Shadowsocks, HTTP/HTTPS) so dual-stack hostnames do
/// not stall or blackhole on an unreachable IPv6 hop.
pub(super) fn order_hops(hops: &mut Vec<SocketAddr>, guard: OutboundGuard) {
    if lacks_physical_v6(guard) {
        if hops.iter().any(|h| h.is_ipv4()) {
            hops.retain(|h| h.is_ipv4() || h.ip().is_loopback());
        }
        hops.sort_by_key(|h| h.is_ipv6());
    }
}

/// UDP hop ordering wrapper delegating to [`order_hops`] across all protocols.
pub(super) fn order_udp_hops(
    hops: &mut Vec<SocketAddr>,
    _protocol: ProxyProtocol,
    guard: OutboundGuard,
) {
    order_hops(hops, guard);
}

pub(super) async fn dial_raw(
    ctx: &EngineContext,
    target: SocketAddr,
    nic: Option<&str>,
    nic_missing_policy: NicMissingPolicy,
    guard: OutboundGuard,
) -> Result<TcpStream> {
    dial_guarded(&ctx.loop_guard, target, nic, nic_missing_policy, guard).await
}

/// A TCP connection that leaves this machine the way `guard` and `nic` say.
pub(crate) async fn dial_guarded(
    loop_guard: &crate::LoopGuard,
    target: SocketAddr,
    nic: Option<&str>,
    nic_missing_policy: NicMissingPolicy,
    guard: OutboundGuard,
) -> Result<TcpStream> {
    let target = canonical(target);
    let prepare = |sock: &TcpSocket, bound_to_nic: bool| {
        if should_apply_guard(guard, bound_to_nic) {
            guard.protect(sock, target).context("TUN 出站防回环失败")?;
        }
        Ok(())
    };
    let connect = async {
        match nic {
            Some(id) => {
                connect_tcp_interface(target, id, nic_missing_policy, MEMBER_TIMEOUT, prepare).await
            }
            None => {
                let sock = if target.is_ipv4() {
                    TcpSocket::new_v4()?
                } else {
                    TcpSocket::new_v6()?
                };
                prepare(&sock, false)?;
                let first = sock.connect(target).await;
                #[cfg(windows)]
                if matches!(guard, OutboundGuard::WindowsUnicastIf { .. })
                    && first
                        .as_ref()
                        .is_err_and(|e| e.kind() == std::io::ErrorKind::AddrNotAvailable)
                {
                    super::windows_egress::invalidate();
                    let retry = if target.is_ipv4() {
                        TcpSocket::new_v4()?
                    } else {
                        TcpSocket::new_v6()?
                    };
                    prepare(&retry, false)?;
                    return Ok(retry.connect(target).await);
                }
                Ok(first)
            }
        }
    };
    let stream = tokio::time::timeout(CONNECT_TIMEOUT, connect).await???;
    let _ = stream.set_nodelay(true);
    crate::udp_socket::configure_tcp_keepalive(&stream);
    let tuple = OutboundFiveTuple {
        proto: TransportProtocol::Tcp,
        local: stream.local_addr()?,
        remote: stream.peer_addr()?,
    };
    loop_guard.register_outbound_socket(tuple);
    Ok(stream)
}

pub(crate) async fn bind_udp(
    target: SocketAddr,
    fallback: IpAddr,
    nic: Option<&str>,
    nic_missing_policy: NicMissingPolicy,
    guard: OutboundGuard,
) -> Result<UdpSocket> {
    let (sock, bound_to_nic) = match nic {
        Some(id) => bind_udp_interface_or_fallback(target, id, nic_missing_policy).await?,
        None if fallback.is_unspecified() && should_apply_guard(guard, false) => {
            if let Some(src) = guard.preferred_bind_ip(target) {
                match UdpSocket::bind((src, 0)).await {
                    Ok(sock) => (sock, false),
                    Err(err) if err.kind() == std::io::ErrorKind::AddrNotAvailable => {
                        #[cfg(windows)]
                        {
                            super::windows_egress::invalidate();
                            if let Some(fresh) = guard.preferred_bind_ip(target) {
                                match UdpSocket::bind((fresh, 0)).await {
                                    Ok(sock) => (sock, false),
                                    Err(_) => (UdpSocket::bind((fallback, 0)).await?, false),
                                }
                            } else {
                                (UdpSocket::bind((fallback, 0)).await?, false)
                            }
                        }
                        #[cfg(not(windows))]
                        {
                            (UdpSocket::bind((fallback, 0)).await?, false)
                        }
                    }
                    Err(err) => return Err(err.into()),
                }
            } else {
                (UdpSocket::bind((fallback, 0)).await?, false)
            }
        }
        None => (UdpSocket::bind((fallback, 0)).await?, false),
    };
    if should_apply_guard(guard, bound_to_nic) {
        guard.protect(&sock, target).context("TUN UDP 防回环失败")?;
    }
    crate::udp_socket::configure_udp_socket(&sock);
    Ok(sock)
}

pub(super) fn validate_socks5_relay_host(bnd: &str, node: &str, hop: IpAddr) -> Result<IpAddr> {
    crate::udp_socket::resolve_socks5_relay_host(bnd, node, hop)
}

/// Where a session's datagrams go.
enum Wire {
    Socket(UdpSocket),
    /// Inside a VPN link.
    Vpn(Box<crate::vpn::VpnRelay>),
}

impl Wire {
    async fn send(&self, data: &[u8]) -> std::io::Result<usize> {
        match self {
            Self::Socket(socket) => socket.send(data).await,
            Self::Vpn(_) => Err(std::io::ErrorKind::Unsupported.into()),
        }
    }

    /// A datagram through the VPN to `target`.
    async fn send_to(&self, target: &wire::Target, data: &[u8]) -> std::io::Result<usize> {
        let Self::Vpn(relay) = self else {
            return Err(std::io::ErrorKind::Unsupported.into());
        };
        relay
            .send_to(&target.host, target.port, data)
            .await
            .map_err(|error| std::io::Error::other(error.to_string()))?;
        Ok(data.len())
    }

    /// The next reply; a VPN's comes framed like a SOCKS5 relay's.
    async fn recv(&self, buf: &mut [u8]) -> std::io::Result<usize> {
        match self {
            Self::Socket(socket) => socket.recv(buf).await,
            Self::Vpn(relay) => std::future::poll_fn(|cx| relay.poll_recv_framed(cx, buf)).await,
        }
    }
}

enum UdpPeer {
    Direct,
    /// Datagrams through a VPN link.
    Vpn,
    Socks5(TcpStream),
    Shadowsocks(shadowsocks::UdpSession),
    Chain(Box<UdpChain>),
}

async fn open_udp(req: &UpstreamTarget, dst: SocketAddr) -> Result<(Wire, UdpPeer)> {
    let (sock, peer, remote) = match &req.action {
        RuleAction::Direct | RuleAction::DirectNic(_) => {
            let any: IpAddr = if dst.is_ipv4() {
                Ipv4Addr::UNSPECIFIED.into()
            } else {
                Ipv6Addr::UNSPECIFIED.into()
            };
            let sock = bind_udp(
                dst,
                any,
                req.nic.as_deref(),
                req.nic_missing_policy,
                req.guard,
            )
            .await?;
            sock.connect(dst).await?;
            (sock, UdpPeer::Direct, dst)
        }
        RuleAction::Proxy(_) => {
            let route = req.node.as_ref().context("缺少代理节点")?;
            ensure!(
                route.carries_udp(),
                "仅支持已启用 UDP 的 SOCKS5、Shadowsocks 或 L2TP 上游"
            );
            // The only server dialed from here; a chain's later hops are
            // reached through it.
            let proxy = route.entry();
            let proxy_host = crate::chain::bare_host(&proxy.host);
            let target_host = req
                .domain
                .as_deref()
                .map(strip_brackets)
                .map(ToOwned::to_owned)
                .unwrap_or_else(|| dst.ip().to_canonical().to_string());
            ensure!(
                req.ctx
                    .loop_guard
                    .check_upstream_loop(&target_host, dst.port(), proxy_host, proxy.port)
                    .is_none(),
                "TUN 上游代理地址回环"
            );
            let mut hops = resolve_proxy_hops(proxy).await?;
            order_udp_hops(&mut hops, proxy.protocol, req.guard);
            // Datagrams are retried by the app; the next session goes direct.
            ensure!(
                !serves_the_node(req, &hops).await,
                "程序自身就是本地代理节点，不再送回节点"
            );
            // FakeIPv6 placeholders resolve remotely on the proxy without leaking local IPv6.
            let is_fake_domain =
                req.domain.is_some() && crate::dns::current().is_some_and(|s| s.owns(dst.ip()));
            if proxy.protocol.is_vpn() {
                let link = crate::vpn::Egress {
                    loop_guard: &req.ctx.loop_guard,
                    outbound: req.guard,
                    nic: req.nic.as_deref(),
                    nic_missing_policy: req.nic_missing_policy,
                }
                .open(route, |server| {
                    ensure_no_upstream_loop(&req.ctx, dst, server)?;
                    if !is_fake_domain && !req.named {
                        ensure_ipv6_guard(&req.ctx, dst, server)?;
                    }
                    Ok(())
                })
                .await?;
                return Ok((Wire::Vpn(Box::new(link.relay()?)), UdpPeer::Vpn));
            }
            let nic = req.nic.as_deref().or(proxy.bind_nic_id.as_deref());
            let mut last_err = None;
            let mut opened = None;
            for hop in hops {
                if let Err(err) = ensure_no_upstream_loop(&req.ctx, dst, hop) {
                    last_err = Some(err);
                    continue;
                }
                if !is_fake_domain && !req.named {
                    if let Err(err) = ensure_ipv6_guard(&req.ctx, dst, hop) {
                        last_err = Some(err);
                        continue;
                    }
                }
                let attempt: Result<(UdpSocket, UdpPeer, SocketAddr)> = async {
                    if route.is_chain() {
                        // Every control connection and the datagrams leave the same way.
                        let member = match nic {
                            Some(id) => Some(resolve_interface(hop, id).await),
                            None => None,
                        };
                        let nic = member.as_deref();
                        let (chain, relay) = UdpChain::connect(route, hop, || {
                            dial_raw(&req.ctx, hop, nic, req.nic_missing_policy, req.guard)
                        })
                        .await?;
                        let any: IpAddr = if hop.is_ipv4() {
                            Ipv4Addr::UNSPECIFIED.into()
                        } else {
                            Ipv6Addr::UNSPECIFIED.into()
                        };
                        let sock =
                            bind_udp(hop, any, nic, req.nic_missing_policy, req.guard).await?;
                        ensure_no_upstream_loop(&req.ctx, dst, relay)?;
                        sock.connect(relay).await?;
                        ensure!(
                            canonical(sock.local_addr()?) != relay,
                            "代理链 UDP 地址回环"
                        );
                        req.ctx.loop_guard.record_server(proxy, hop.ip());
                        Ok((sock, UdpPeer::Chain(Box::new(chain)), relay))
                    } else if proxy.protocol == ProxyProtocol::Shadowsocks {
                        let ss = shadowsocks::UdpSession::from_node(proxy)?;
                        let any: IpAddr = if hop.is_ipv4() {
                            Ipv4Addr::UNSPECIFIED.into()
                        } else {
                            Ipv6Addr::UNSPECIFIED.into()
                        };
                        let sock =
                            bind_udp(hop, any, nic, req.nic_missing_policy, req.guard).await?;
                        ensure!(
                            canonical(sock.local_addr()?) != hop,
                            "Shadowsocks UDP 地址回环"
                        );
                        sock.connect(hop).await?;
                        req.ctx.loop_guard.record_server(proxy, hop.ip());
                        Ok((sock, UdpPeer::Shadowsocks(ss), hop))
                    } else {
                        // The control connection and the relay socket must leave the same way.
                        let member = match nic {
                            Some(id) => Some(resolve_interface(hop, id).await),
                            None => None,
                        };
                        let nic = member.as_deref();
                        let mut ctl =
                            dial_raw(&req.ctx, hop, nic, req.nic_missing_policy, req.guard).await?;
                        crate::udp_socket::configure_tcp_keepalive(&ctl);
                        let sock = bind_udp(
                            hop,
                            ctl.local_addr()?.ip().to_canonical(),
                            nic,
                            req.nic_missing_policy,
                            req.guard,
                        )
                        .await?;
                        let local = canonical(sock.local_addr()?);
                        // RFC 1928 §4: advertise 0.0.0.0:0 / [::]:0 so the relay learns
                        // the post-NAT source address from the first UDP datagram.
                        let assoc_host = crate::udp_socket::socks5_udp_associate_zero(hop);
                        let assoc = socks5::request(
                            &mut ctl,
                            Credentials::of(proxy),
                            socks5::UDP_ASSOCIATE,
                            assoc_host,
                            0,
                        );
                        let (host, port) = tokio::time::timeout(CONNECT_TIMEOUT, assoc).await??;
                        ensure!(port != 0, "SOCKS5 UDP 中继端口无效");
                        let relay = SocketAddr::new(
                            validate_socks5_relay_host(&host, &proxy.host, hop.ip())?,
                            port,
                        );
                        ensure!(local != relay, "SOCKS5 UDP 中继地址回环");
                        ensure_no_upstream_loop(&req.ctx, dst, relay)?;
                        sock.connect(relay).await?;
                        req.ctx.loop_guard.record_server(proxy, hop.ip());
                        Ok((sock, UdpPeer::Socks5(ctl), relay))
                    }
                }
                .await;
                match attempt {
                    Ok(triple) => {
                        opened = Some(triple);
                        break;
                    }
                    Err(err) => last_err = Some(err),
                }
            }
            opened.ok_or_else(|| {
                last_err.unwrap_or_else(|| anyhow::anyhow!("无法解析代理节点地址"))
            })?
        }
        _ => bail!("不支持的 TUN UDP 路由动作"),
    };
    let tuple = OutboundFiveTuple {
        proto: TransportProtocol::Udp,
        local: sock.local_addr()?,
        remote,
    };
    req.ctx.loop_guard.register_outbound_socket(tuple);
    Ok((Wire::Socket(sock), peer))
}

/// DNS questions for a route that carries no UDP go through it over TCP, which
/// resolvers answer on the same port. Without this no name resolves behind an
/// HTTP node or a chain with a hop that relays no UDP.
async fn run_dns_over_tcp(
    req: UpstreamTarget,
    src: SocketAddr,
    idle: Duration,
    mut rx: mpsc::Receiver<Vec<u8>>,
    reply: UdpReply,
    route: UpstreamRoute,
) {
    let dst = canonical(req.dst);
    let server = DnsUpstream::Plain(dst);
    let host = req.domain.clone().unwrap_or_else(|| dst.ip().to_string());
    let mut failed = false;
    while let Ok(Some(query)) = tokio::time::timeout(idle, rx.recv()).await {
        let protection = req.ctx.protection.load_full();
        if let Some(reason) = req
            .ctx
            .loop_guard
            .check_dns_query(&query, true, &protection)
        {
            let proc_label = if req.process_name.is_empty() {
                "tun"
            } else {
                &req.process_name
            };
            req.ctx.telemetry.mem_logs().push(
                proxyfilter_core::MemLogLevel::Warn,
                proxyfilter_core::MemLogCategory::Bypass,
                "dns-guard",
                format!("Blocked UDP DNS query ({proc_label}) -> {dst}: {reason:?}"),
            );
            continue;
        }
        let ask = async {
            let (io, _, _) = tunnel_to(&req, &route, host.clone(), dst.port())
                .await?
                .into_parts();
            crate::dns::over_stream(io, &server, &query).await
        };
        let answer = match tokio::time::timeout(CONNECT_TIMEOUT, ask).await {
            Ok(Ok(answer)) => answer,
            _ => {
                failed = true;
                continue;
            }
        };
        failed = false;
        req.flow.add_bytes(query.len() as u64, 0);
        let answer = crate::dns::wire::fit_udp(&query, answer);
        let len = answer.len() as u64;
        if !reply.send(req.dst, src, &answer).await {
            break;
        }
        req.flow.add_bytes(0, len);
    }
    if failed {
        req.flow.end_relay(proxyfilter_core::FailureReason::Other);
    } else {
        req.flow.close();
    }
}

/// Where the replies of one UDP session go.
pub(crate) enum UdpReply {
    /// Complete IP packets from the destination back to the app, for the TUN device.
    IpPacket(mpsc::Sender<Vec<u8>>, Waker),
    /// Bare payloads; a redirect engine's return path supplies the addressing.
    #[cfg_attr(windows, allow(dead_code))]
    Payload(mpsc::Sender<Vec<u8>>),
}

impl UdpReply {
    /// Hand `payload`, sent by `from`, back to the app at `to`. `false` once
    /// nobody takes replies anymore.
    async fn send(&self, from: SocketAddr, to: SocketAddr, payload: &[u8]) -> bool {
        match self {
            Self::IpPacket(tx, wake) => {
                let Some(packet) = build_udp_packet(from, to, payload) else {
                    let dropped = DROPPED_UDP_REPLIES.fetch_add(1, Ordering::Relaxed) + 1;
                    tracing::warn!(
                        %from,
                        %to,
                        len = payload.len(),
                        dropped,
                        "failed to build TUN UDP reply packet"
                    );
                    return true;
                };
                let sent = tx.send(packet).await.is_ok();
                wake();
                sent
            }
            Self::Payload(tx) => tx.send(payload.to_vec()).await.is_ok(),
        }
    }

    /// Inject a pre-built raw IP packet (such as an ICMP Fragmentation Needed /
    /// Packet Too Big response) back to the TUN device.
    async fn send_raw_packet(&self, packet: Vec<u8>) -> bool {
        match self {
            Self::IpPacket(tx, wake) => {
                let sent = tx.send(packet).await.is_ok();
                wake();
                sent
            }
            Self::Payload(_) => true,
        }
    }
}

/// Classify a UDP socket open/handshake failure into a fixed diagnostic tag
/// without leaking error chains, addresses, or credentials.
pub(super) fn udp_open_tag(err: &anyhow::Error, proxied: bool) -> &'static str {
    for cause in err.chain() {
        if cause.is::<tokio::time::error::Elapsed>() {
            return "timeout";
        }
        if let Some(io) = cause.downcast_ref::<std::io::Error>() {
            return match io.kind() {
                std::io::ErrorKind::ConnectionRefused => "refused",
                std::io::ErrorKind::AddrNotAvailable => "addr-not-available",
                std::io::ErrorKind::TimedOut => "timeout",
                std::io::ErrorKind::NetworkUnreachable | std::io::ErrorKind::HostUnreachable => {
                    "unreachable"
                }
                _ => match io.raw_os_error() {
                    Some(10049) => "addr-not-available",
                    Some(10051 | 10065) => "unreachable",
                    Some(10061) => "refused",
                    _ => "io-error",
                },
            };
        }
    }
    let msg = err.to_string();
    if msg.contains("SOCKS5 upstream refused") {
        "socks5-udp-refused"
    } else if msg.contains("SOCKS5 UDP 中继不匹配") || msg.contains("SOCKS5 UDP 中继主机无效")
    {
        "socks5-relay-mismatch"
    } else if msg.contains("SOCKS5 UDP 中继端口无效") {
        "socks5-invalid-port"
    } else if msg.contains("SOCKS5 upstream rejected the credentials")
        || msg.contains("SOCKS5 upstream accepts none")
        || msg.contains("SOCKS5 upstream selected an unsupported")
    {
        "socks5-auth-failed"
    } else if msg.contains("回环") || msg.contains("本地代理端口") || msg.contains("不再送回节点")
    {
        "proxy-loop"
    } else if msg.contains("IPv6 防泄漏") {
        "ipv6-guard"
    } else if msg.contains("无法解析") {
        "resolve-failed"
    } else if proxied {
        "proxy-udp-error"
    } else {
        "other"
    }
}

pub(crate) async fn run_udp(
    req: UpstreamTarget,
    src: SocketAddr,
    idle: Duration,
    mut rx: mpsc::Receiver<Vec<u8>>,
    reply: UdpReply,
) {
    if req.dst.port() == 53 && matches!(req.action, RuleAction::Proxy(_)) {
        if let Some(route) = req.node.clone().filter(|route| !route.carries_udp()) {
            run_dns_over_tcp(req, src, idle, rx, reply, route).await;
            return;
        }
    }
    let start = Instant::now();
    let mut name = NameProbe::new(&req.flow);
    let dst = canonical(req.dst);
    // A FakeIP or domain-addressed destination carries its domain: direct flows
    // go to the real address, proxied flows hand the domain to the relay.
    // Replies keep the address the app sent to.
    let fake_domain = req.domain.as_deref().filter(|_| {
        dst.ip().is_unspecified()
            || req.named
            || crate::dns::current().is_some_and(|s| s.owns(dst.ip()))
    });
    let mut upstream_dst = dst;
    if let (Some(domain), RuleAction::Direct | RuleAction::DirectNic(_)) =
        (fake_domain, &req.action)
    {
        let dns = req.ctx.dns_cfg.load_full();
        let app_is_v4 = src.is_ipv4();
        let allow_cross_family = dst.ip().is_unspecified() && matches!(reply, UdpReply::Payload(_));
        let real = crate::dns::resolve_direct(domain, dst.port())
            .await
            .ok()
            .and_then(|all| {
                let mut candidates: Vec<SocketAddr> = all
                    .into_iter()
                    .map(canonical)
                    .filter(|a| {
                        let want_v4 = if allow_cross_family {
                            a.is_ipv4()
                        } else {
                            app_is_v4
                        };
                        direct_fake_candidate_allowed(*a, want_v4, req.guard)
                    })
                    .collect();
                if allow_cross_family {
                    candidates.sort_by_key(|a| a.is_ipv4() != app_is_v4);
                }
                candidates.into_iter().take(8).find(|a| {
                    let ip_str = a.ip().to_string();
                    !req.ctx.loop_guard.targets_listener(&ip_str, a.port())
                        && !(dns.bypass_lan_multicast
                            && proxyfilter_core::is_multicast_or_link_local(a.ip()))
                        && direct_ip_allowed_by_rules(&req, *a, TransportProtocol::Udp)
                })
            });
        let Some(real) = real else {
            req.flow.fail_with(proxyfilter_core::FailureReason::Resolve);
            return;
        };
        upstream_dst = real;
    }
    let log_label = if req.process_name.is_empty() {
        "tun"
    } else {
        req.process_name.as_str()
    };
    let (sock, mut peer) = match open_udp(&req, upstream_dst).await {
        Ok(opened) => opened,
        Err(err) => {
            let proxied = matches!(req.action, RuleAction::Proxy(_));
            let reason = crate::failure::classify(&err, proxied);
            let tag = udp_open_tag(&err, proxied);
            crate::failure::log_dial_failure(
                req.ctx.telemetry.mem_logs(),
                log_label,
                req.dst,
                proxied,
                format!("TUN UDP open failed -> {} ({reason:?}, {tag})", req.dst),
            );
            req.flow.fail_with(reason);
            return;
        }
    };
    req.flow
        .set_rtt_ms(start.elapsed().as_millis().min(u32::MAX as u128) as u32);
    let proxied = !matches!(peer, UdpPeer::Direct);
    let effective_mtu = effective_udp_mtu_with_physical(
        &req.action,
        req.node.as_ref(),
        req.dst.is_ipv6(),
        req.guard.physical_mtu(req.dst.is_ipv6()),
    );
    let target = proxied.then(|| {
        if let Some(host) = fake_domain {
            wire::Target {
                host: host.trim_end_matches('.').to_ascii_lowercase(),
                port: dst.port(),
            }
        } else {
            wire::Target {
                host: dst.ip().to_canonical().to_string(),
                port: dst.port(),
            }
        }
    });
    let mut target = target;
    if let (Some(asked), Some(route)) = (target.as_mut(), req.node.as_ref()) {
        let resolved = crate::dns::resolve_through(&route.exit, &asked.host, |host, port| {
            tunnel_to(&req, route, host, port)
        })
        .await;
        match resolved {
            Ok(Some(ip)) => asked.host = ip.to_string(),
            Ok(None) => {}
            Err(_) => {
                req.flow.fail_with(proxyfilter_core::FailureReason::Resolve);
                return;
            }
        }
    }
    let hdr = match (&peer, &target) {
        (UdpPeer::Socks5(_), Some(target)) => match wire::target_header(target) {
            Some(h) => Some(h),
            None => {
                req.flow.fail();
                return;
            }
        },
        _ => None,
    };
    let (mut rbuf, mut ctl_buf, mut failed) = (vec![0u8; 65_535], [0u8; 1], false);
    let mut send_buf = Vec::new();
    let deadline = tokio::time::sleep(idle);
    tokio::pin!(deadline);
    loop {
        tokio::select! {
            biased;
            _ = req.flow.aborted() => break,
            res = async {
                match &mut peer {
                    UdpPeer::Socks5(ctl) => ctl.read(&mut ctl_buf).await,
                    UdpPeer::Chain(chain) => chain.closed().await.map(|()| 0),
                    UdpPeer::Direct | UdpPeer::Shadowsocks(_) | UdpPeer::Vpn => {
                        std::future::pending().await
                    }
                }
            } => {
                if let Err(err) = res {
                    let reason = crate::failure::io_reason(err.kind());
                    req.ctx.telemetry.mem_logs().push_sampled(
                        MemLogLevel::Warn,
                        MemLogCategory::Error,
                        log_label,
                        format!("TUN UDP control channel closed -> {} ({reason:?})", req.dst),
                    );
                    failed = true;
                } else if !matches!(res, Ok(0)) {
                    failed = true;
                }
                break;
            }
            _ = &mut deadline => break,
            maybe = rx.recv() => {
                let Some(data) = maybe else { break; };
                name.datagram(&req.flow, &data);
                // Port 53 questions get the same checks as Mixed; a refused
                // datagram is dropped, the session stays.
                if dst.port() == 53 {
                    let protection = req.ctx.protection.load_full();
                    if let Some(reason) =
                        req.ctx
                            .loop_guard
                            .check_dns_query(&data, proxied, &protection)
                    {
                        req.ctx.telemetry.mem_logs().push(
                            MemLogLevel::Warn,
                            MemLogCategory::Bypass,
                            "dns-guard",
                            format!("Blocked UDP DNS query ({log_label}) -> {dst}: {reason:?}"),
                        );
                        continue;
                    }
                }
                let sent = match (&peer, &hdr, &target) {
                    (UdpPeer::Vpn, _, Some(t)) => sock.send_to(t, &data).await,
                    (UdpPeer::Socks5(_), Some(h), _) => {
                        send_buf.clear();
                        send_buf.reserve(h.len() + data.len());
                        send_buf.extend_from_slice(h);
                        send_buf.extend_from_slice(&data);
                        sock.send(&send_buf).await
                    }
                    (UdpPeer::Shadowsocks(ss), _, Some(t)) => match ss.seal(&t.host, t.port, &data) {
                        Ok(pkt) => sock.send(&pkt).await,
                        Err(_) => {
                            req.ctx.telemetry.mem_logs().push_sampled(
                                MemLogLevel::Warn,
                                MemLogCategory::Error,
                                log_label,
                                format!("TUN UDP Shadowsocks seal failed -> {}", req.dst),
                            );
                            failed = true;
                            break;
                        }
                    },
                    (UdpPeer::Chain(chain), _, Some(t)) => match chain.seal(&t.host, t.port, &data) {
                        Ok(pkt) => sock.send(&pkt).await,
                        Err(_) => { failed = true; break; }
                    },
                    _ => sock.send(&data).await,
                };
                if let Err(err) = sent {
                    if crate::udp_socket::is_msg_too_long(&err) {
                        if let Some(orig) = build_udp_packet(src, req.dst, &data) {
                            if let Some(icmp) = build_frag_needed(src, req.dst, &orig, effective_mtu) {
                                let _ = reply.send_raw_packet(icmp).await;
                            }
                        }
                        req.ctx.telemetry.mem_logs().push_sampled(
                            MemLogLevel::Warn,
                            MemLogCategory::Engine,
                            log_label,
                            format!(
                                "TUN UDP datagram exceeded path MTU -> {} (notified MTU {effective_mtu})",
                                req.dst
                            ),
                        );
                        continue;
                    }
                    if crate::udp_socket::is_transient_udp_error(&err) {
                        req.ctx.telemetry.mem_logs().push_sampled(
                            MemLogLevel::Warn,
                            MemLogCategory::Error,
                            log_label,
                            format!(
                                "TUN UDP transient send error -> {} ({:?})",
                                req.dst,
                                crate::failure::io_reason(err.kind())
                            ),
                        );
                        continue;
                    }
                    req.ctx.telemetry.mem_logs().push_sampled(
                        MemLogLevel::Error,
                        MemLogCategory::Error,
                        log_label,
                        format!(
                            "TUN UDP send failed -> {} ({:?})",
                            req.dst,
                            crate::failure::io_reason(err.kind())
                        ),
                    );
                    failed = true;
                    break;
                }
                req.flow.add_bytes(data.len() as u64, 0);
                deadline.as_mut().reset(tokio::time::Instant::now() + idle);
            }
            recv = sock.recv(&mut rbuf) => match recv {
                Ok(n) if n > 0 => {
                    let owned_payload;
                    let payload = match (&peer, &target) {
                        (UdpPeer::Socks5(_) | UdpPeer::Vpn, Some(expected)) => {
                            let Some(f) = wire::Datagram::parse_raw(&rbuf[..n]) else { continue; };
                            if !expected.accepts_reply(&f.target) { continue; }
                            f.payload
                        }
                        (UdpPeer::Shadowsocks(ss), Some(expected)) => {
                            let Some(((host, port), data)) = ss.open(&rbuf[..n]) else { continue; };
                            if !expected.accepts_reply(&wire::Target { host, port }) { continue; }
                            owned_payload = data;
                            &owned_payload
                        }
                        (UdpPeer::Chain(chain), Some(expected)) => {
                            let Some(((host, port), data)) = chain.open(&rbuf[..n]) else { continue; };
                            if !expected.accepts_reply(&wire::Target { host, port }) { continue; }
                            owned_payload = data;
                            &owned_payload
                        }
                        _ => &rbuf[..n],
                    };
                    let payload_len = payload.len() as u64;
                    if !reply.send(req.dst, src, payload).await {
                        break;
                    }
                    req.flow.add_bytes(0, payload_len);
                    deadline.as_mut().reset(tokio::time::Instant::now() + idle);
                }
                Ok(_) => continue,
                Err(err) if crate::udp_socket::is_transient_udp_error(&err) => {
                    req.ctx.telemetry.mem_logs().push_sampled(
                        MemLogLevel::Warn,
                        MemLogCategory::Error,
                        log_label,
                        format!(
                            "TUN UDP transient recv error -> {} ({:?})",
                            req.dst,
                            crate::failure::io_reason(err.kind())
                        ),
                    );
                    continue;
                }
                Err(err) => {
                    req.ctx.telemetry.mem_logs().push_sampled(
                        MemLogLevel::Error,
                        MemLogCategory::Error,
                        log_label,
                        format!(
                            "TUN UDP recv failed -> {} ({:?})",
                            req.dst,
                            crate::failure::io_reason(err.kind())
                        ),
                    );
                    failed = true;
                    break;
                }
            }
        }
    }
    if failed {
        req.flow.end_relay(proxyfilter_core::FailureReason::Other);
    } else {
        req.flow.close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::TcpListener;

    #[tokio::test]
    async fn http_connect_preserves_server_first_payload_after_headers() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let proxy_addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            let mut req_buf = [0u8; 512];
            let _ = sock.read(&mut req_buf).await.unwrap();
            // Send the 200 head and server-speaks-first banner in one write so a
            // buffered reader that drops unread bytes would lose the banner.
            sock.write_all(b"HTTP/1.1 200 Connection Established\r\n\r\nSSH-2.0-Test\r\n")
                .await
                .unwrap();
            sock.shutdown().await.unwrap();
        });

        let stream = TcpStream::connect(proxy_addr).await.unwrap();
        let proxy = ProxyNode {
            ipsec_psk: None,
            id: "http-p".into(),
            name: "http-p".into(),
            host: proxy_addr.ip().to_string(),
            port: proxy_addr.port(),
            protocol: ProxyProtocol::Http,
            supports_udp: false,
            username: None,
            password: None,
            cipher: None,
            tls_skip_verify: false,
            bind_nic_id: None,
            dns: Vec::new(),
            latency_ms: None,
            healthy: true,
            tags: vec![],
        };
        let mut stream = crate::chain::tunnel(
            UpstreamStream::new(stream).unwrap(),
            &proxy,
            "203.0.113.5",
            22,
        )
        .await
        .unwrap();
        let mut banner = Vec::new();
        stream.read_to_end(&mut banner).await.unwrap();
        assert_eq!(banner, b"SSH-2.0-Test\r\n");
        server.await.unwrap();
    }
}

#[cfg(test)]
mod guard_tests {
    use super::*;
    use crate::tun::stack::tests_support::make_test_context;
    use proxyfilter_core::{DnsAndLeakConfig, RuleAction};

    #[test]
    fn ipv6_destinations_never_ride_an_ipv4_proxy_while_the_guard_is_on() {
        let ctx = make_test_context(RuleAction::Direct, DnsAndLeakConfig::default(), true);
        let v6: SocketAddr = "[2001:db8::1]:443".parse().unwrap();
        let v4: SocketAddr = "198.51.100.1:443".parse().unwrap();
        let hop4: SocketAddr = "203.0.113.9:1080".parse().unwrap();
        let hop6: SocketAddr = "[2001:db8::9]:1080".parse().unwrap();
        assert!(ensure_ipv6_guard(&ctx, v6, hop4).is_err());
        assert!(ensure_ipv6_guard(&ctx, v6, hop6).is_ok());
        assert!(ensure_ipv6_guard(&ctx, v4, hop4).is_ok());
        let mut off = (**ctx.protection.load()).clone();
        off.dns_ip_leak_protection = false;
        ctx.protection.store(Arc::new(off));
        assert!(ensure_ipv6_guard(&ctx, v6, hop4).is_ok());
    }

    #[test]
    fn all_proxy_protocols_prefer_ipv4_when_guard_has_no_physical_ipv6() {
        let v6_hop: SocketAddr = "[2001:db8::9]:8388".parse().unwrap();
        let v4_hop: SocketAddr = "203.0.113.9:8388".parse().unwrap();
        let loopback_v6: SocketAddr = "[::1]:8388".parse().unwrap();

        for protocol in [
            ProxyProtocol::Shadowsocks,
            ProxyProtocol::Socks5,
            ProxyProtocol::Http,
            ProxyProtocol::Https,
        ] {
            for guard in [
                OutboundGuard::WindowsUnicastIf { v4: 5, v6: None },
                OutboundGuard::MacBoundInterfaces { v4: 3, v6: None },
            ] {
                let mut hops = vec![v6_hop, v4_hop];
                order_udp_hops(&mut hops, protocol, guard);
                assert_eq!(hops, vec![v4_hop], "{protocol:?} {guard:?}");

                let mut with_loopback = vec![v6_hop, loopback_v6, v4_hop];
                order_hops(&mut with_loopback, guard);
                assert_eq!(with_loopback, vec![v4_hop, loopback_v6]);
            }

            // When physical IPv6 exists, dual-stack IPv6-first order is preserved.
            let mut hops = vec![v6_hop, v4_hop];
            order_udp_hops(
                &mut hops,
                protocol,
                OutboundGuard::WindowsUnicastIf { v4: 5, v6: Some(7) },
            );
            assert_eq!(hops, vec![v6_hop, v4_hop]);
        }
    }

    #[test]
    fn direct_fake_candidate_filters_by_family_and_physical_v6() {
        let v4: SocketAddr = "203.0.113.10:443".parse().unwrap();
        let v6: SocketAddr = "[2001:db8::10]:443".parse().unwrap();
        let lo_v6: SocketAddr = "[::1]:443".parse().unwrap();
        let no_v6 = OutboundGuard::WindowsUnicastIf { v4: 5, v6: None };
        let with_v6 = OutboundGuard::WindowsUnicastIf { v4: 5, v6: Some(7) };

        assert!(direct_fake_candidate_allowed(v4, true, no_v6));
        assert!(!direct_fake_candidate_allowed(v6, true, no_v6));
        assert!(!direct_fake_candidate_allowed(v4, false, no_v6));
        assert!(!direct_fake_candidate_allowed(v6, false, no_v6));
        assert!(direct_fake_candidate_allowed(lo_v6, false, no_v6));
        assert!(direct_fake_candidate_allowed(v6, false, with_v6));
    }

    #[tokio::test]
    async fn udp_reply_tracks_dropped_unframeable_packets() {
        let before = dropped_udp_reply_count();
        let (tx, _rx) = mpsc::channel(4);
        let wake: Waker = Arc::new(|| {});
        let reply = UdpReply::IpPacket(tx, wake);
        let v4: SocketAddr = "198.18.0.2:40000".parse().unwrap();
        let v6: SocketAddr = "[2001:db8::1]:53".parse().unwrap();
        // Mismatched IP families fail build_udp_packet and increment counter.
        assert!(reply.send(v6, v4, b"bad").await);
        assert_eq!(dropped_udp_reply_count(), before + 1);
    }

    #[tokio::test]
    async fn direct_udp_resolves_domain_when_dst_ip_is_unspecified() {
        let echo = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let echo_port = echo.local_addr().unwrap().port();
        tokio::spawn(async move {
            let mut buf = [0u8; 64];
            if let Ok((n, from)) = echo.recv_from(&mut buf).await {
                let _ = echo.send_to(&buf[..n], from).await;
            }
        });
        let ctx = make_test_context(RuleAction::Direct, DnsAndLeakConfig::default(), false);
        let record = proxyfilter_core::ConnectionRecord {
            id: 1,
            timestamp_ms: 0,
            pid: 0,
            process_name: "test".into(),
            process_path: String::new(),
            protocol: TransportProtocol::Udp,
            is_ipv6: false,
            src_addr: "127.0.0.1:40000".into(),
            dst_host: "localhost".into(),
            dst_ip: None,
            dst_port: echo_port,
            rule_name: "default".into(),
            rule_source: proxyfilter_core::RuleSource::Default,
            action_label: "Direct".into(),
            engine_used: proxyfilter_core::EngineMode::MixedInbound,
            nic_name: String::new(),
            up_bytes: 0,
            down_bytes: 0,
            rtt_ms: 0,
            lifetime_ms: 0,
            state: proxyfilter_core::ConnectionState::Active,
            failure: None,
        };
        let flow = ctx
            .telemetry
            .begin_flow(record, 0, &RuleAction::Direct, true);
        let req = UpstreamTarget {
            ctx,
            dst: SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), echo_port),
            domain: Some("localhost".into()),
            named: false,
            pid: 0,
            process_name: "test".into(),
            process_path: String::new(),
            action: RuleAction::Direct,
            node: None,
            nic: None,
            nic_missing_policy: NicMissingPolicy::default(),
            guard: OutboundGuard::None,
            flow,
        };
        let (tx, rx) = mpsc::channel(4);
        let (reply_tx, mut reply_rx) = mpsc::channel(4);
        tx.send(b"hello-unspec".to_vec()).await.unwrap();
        let src: SocketAddr = "127.0.0.1:40000".parse().unwrap();
        let task = tokio::spawn(run_udp(
            req,
            src,
            Duration::from_secs(2),
            rx,
            UdpReply::Payload(reply_tx),
        ));
        let got = tokio::time::timeout(Duration::from_secs(2), reply_rx.recv())
            .await
            .expect("UDP reply before timeout")
            .expect("non-empty UDP reply");
        assert_eq!(got, b"hello-unspec");
        drop(tx);
        task.await.unwrap();
    }
}

#[cfg(test)]
#[path = "upstream_dns_tests.rs"]
mod dns_tests;
