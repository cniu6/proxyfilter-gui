//! Outbound TCP and UDP relay workers for the Layer-3 TUN stack.

use super::device::OutboundGuard;
use super::stack::build_udp_packet;
use crate::mixed::{socks, udp::wire};
use crate::nic::{bind_tcp_interface_or_fallback, bind_udp_interface_or_fallback};
use crate::{EngineContext, OutboundFiveTuple};
use anyhow::{bail, ensure, Context, Result};
use proxyfilter_core::telemetry::FlowGuard;
use proxyfilter_core::{
    NicMissingPolicy, ProxyNode, ProxyProtocol, RuleAction, TransportProtocol, UpstreamRoute,
};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{lookup_host, TcpSocket, TcpStream, UdpSocket};
use tokio::sync::mpsc;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);

pub(crate) struct UpstreamTarget {
    pub ctx: Arc<EngineContext>,
    pub dst: SocketAddr,
    pub action: RuleAction,
    /// Upstream path for a proxied flow: one node, or every hop of a chain.
    pub node: Option<UpstreamRoute>,
    pub nic: Option<String>,
    pub nic_missing_policy: NicMissingPolicy,
    pub guard: OutboundGuard,
    pub flow: FlowGuard,
}

fn canonical(addr: SocketAddr) -> SocketAddr {
    SocketAddr::new(addr.ip().to_canonical(), addr.port())
}

fn strip_brackets(host: &str) -> &str {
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
    let hop_ip = hop.ip().to_string();
    ensure!(
        !ctx.loop_guard.targets_listener(&hop_ip, hop.port()),
        "TUN 上游指向本地代理端口"
    );
    ensure!(
        ctx.loop_guard
            .check_upstream_loop(&dst_ip, dst.port(), &hop_ip, hop.port())
            .is_none(),
        "TUN 上游代理地址回环"
    );
    Ok(())
}

/// The IPv6 leak guard Mixed applies: with it on, an IPv6 destination is not
/// sent through a proxy reached over IPv4.
fn ensure_ipv6_guard(ctx: &EngineContext, dst: SocketAddr, hop: SocketAddr) -> Result<()> {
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

pub(super) async fn run_tcp(
    req: UpstreamTarget,
    mut to_upstream: mpsc::Receiver<Vec<u8>>,
    from_upstream: mpsc::Sender<Vec<u8>>,
) {
    let start = Instant::now();
    let Ok(upstream) = connect_tcp(&req, canonical(req.dst)).await else {
        req.flow.fail();
        return;
    };
    req.flow
        .set_rtt_ms(start.elapsed().as_millis().min(u32::MAX as u128) as u32);
    let (mut reader, mut writer) = tokio::io::split(upstream);
    let flow = &req.flow;
    // TCP DNS gets the same per-question checks as Mixed.
    let protection = req.ctx.protection.load_full();
    let proxied = matches!(req.action, RuleAction::Proxy(_));
    let mut dns = (req.dst.port() == 53).then(crate::loop_guard::DnsFrames::default);
    let up = async {
        while let Some(chunk) = to_upstream.recv().await {
            let chunk = match dns.as_mut() {
                Some(frames) => {
                    match frames.push(&chunk, &req.ctx.loop_guard, &protection, proxied) {
                        Ok(ready) => ready,
                        Err(_) => break,
                    }
                }
                None => chunk,
            };
            if writer.write_all(&chunk).await.is_err() {
                break;
            }
            flow.add_bytes(chunk.len() as u64, 0);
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
                    Ok(0) | Err(_) => break,
                    Ok(n) => n,
                },
            };
            if from_upstream.send(buf[..n].to_vec()).await.is_err() {
                break;
            }
            flow.add_bytes(0, n as u64);
        }
        drop(from_upstream);
    };
    let _ = tokio::join!(up, down);
    req.flow.close();
}

pub(crate) async fn connect_tcp(req: &UpstreamTarget, dst: SocketAddr) -> Result<TcpStream> {
    match &req.action {
        RuleAction::Direct | RuleAction::DirectNic(_) => {
            dial_raw(
                &req.ctx,
                dst,
                req.nic.as_deref(),
                req.nic_missing_policy,
                req.guard,
            )
            .await
        }
        RuleAction::Proxy(_) => {
            let route = req.node.as_ref().context("缺少代理节点")?;
            crate::chain::check_route(route)?;
            let entry = route.entry();
            let hop = resolve_proxy_hop(entry).await?;
            ensure_no_upstream_loop(&req.ctx, dst, hop)?;
            ensure_ipv6_guard(&req.ctx, dst, hop)?;
            for later in route.onward() {
                if let Ok(ip) = crate::chain::bare_host(&later.host).parse::<IpAddr>() {
                    ensure_no_upstream_loop(&req.ctx, dst, SocketAddr::new(ip, later.port))?;
                }
            }
            let nic = req.nic.as_deref().or(entry.bind_nic_id.as_deref());
            let mut stream =
                dial_raw(&req.ctx, hop, nic, req.nic_missing_policy, req.guard).await?;
            crate::chain::reach_exit(&mut stream, route).await?;
            let proxy = &route.exit;
            let connected = match proxy.protocol {
                ProxyProtocol::Http => http_connect(stream, dst).await?,
                ProxyProtocol::Socks5 => {
                    let dst_ip = dst.ip().to_string();
                    let hs = socks::upstream(&mut stream, 1, &dst_ip, dst.port());
                    tokio::time::timeout(CONNECT_TIMEOUT, hs).await??;
                    stream
                }
                _ => bail!("TUN 引擎暂不支持该上游代理协议"),
            };
            // Only the entry hop is dialed from this machine; later hops are
            // reached through it, so the entry is the server to remember.
            req.ctx.loop_guard.record_server(entry, hop.ip());
            Ok(connected)
        }
        _ => bail!("不支持的 TUN 路由动作"),
    }
}

async fn http_connect(mut stream: TcpStream, dst: SocketAddr) -> Result<TcpStream> {
    let head = format!("CONNECT {dst} HTTP/1.1\r\nHost: {dst}\r\n\r\n");
    tokio::time::timeout(CONNECT_TIMEOUT, async {
        stream.write_all(head.as_bytes()).await?;
        let mut reader = BufReader::new(stream);
        let mut line = String::new();
        reader.read_line(&mut line).await?;
        ensure!(
            line.starts_with("HTTP/1.1 200") || line.starts_with("HTTP/1.0 200"),
            "HTTP 上游拒绝 TUN CONNECT: {}",
            line.trim()
        );
        loop {
            line.clear();
            if reader.read_line(&mut line).await? == 0 || line == "\r\n" {
                break;
            }
        }
        Ok(reader.into_inner())
    })
    .await?
}

async fn resolve_proxy_hop(proxy: &ProxyNode) -> Result<SocketAddr> {
    ensure!(
        proxy.username.is_none() && proxy.password.is_none(),
        "上游节点暂不支持认证"
    );
    let addr = lookup_host((strip_brackets(&proxy.host), proxy.port))
        .await?
        .next()
        .context("无法解析代理节点地址")?;
    Ok(canonical(addr))
}

async fn dial_raw(
    ctx: &EngineContext,
    target: SocketAddr,
    nic: Option<&str>,
    nic_missing_policy: NicMissingPolicy,
    guard: OutboundGuard,
) -> Result<TcpStream> {
    let target = canonical(target);
    let sock = if target.is_ipv4() {
        TcpSocket::new_v4()?
    } else {
        TcpSocket::new_v6()?
    };
    let bound_to_nic = if let Some(id) = nic {
        bind_tcp_interface_or_fallback(&sock, target, id, nic_missing_policy).await?
    } else {
        false
    };
    if should_apply_guard(guard, bound_to_nic) {
        guard.protect(&sock, target).context("TUN 出站防回环失败")?;
    }
    let stream = tokio::time::timeout(CONNECT_TIMEOUT, sock.connect(target)).await??;
    let tuple = OutboundFiveTuple {
        proto: TransportProtocol::Tcp,
        local: stream.local_addr()?,
        remote: stream.peer_addr()?,
    };
    ctx.loop_guard.register_outbound_socket(tuple);
    Ok(stream)
}

async fn bind_udp(
    target: SocketAddr,
    fallback: IpAddr,
    nic: Option<&str>,
    nic_missing_policy: NicMissingPolicy,
    guard: OutboundGuard,
) -> Result<UdpSocket> {
    let (sock, bound_to_nic) = match nic {
        Some(id) => bind_udp_interface_or_fallback(target, id, nic_missing_policy).await?,
        None => (UdpSocket::bind((fallback, 0)).await?, false),
    };
    if should_apply_guard(guard, bound_to_nic) {
        guard.protect(&sock, target).context("TUN UDP 防回环失败")?;
    }
    Ok(sock)
}

pub(super) fn validate_socks5_relay_host(bnd: &str, node: &str, hop: IpAddr) -> Result<IpAddr> {
    let hop = hop.to_canonical();
    if bnd.eq_ignore_ascii_case(strip_brackets(node)) {
        return Ok(hop);
    }
    let ip = bnd.parse::<IpAddr>().context("SOCKS5 UDP 中继主机无效")?;
    let ip = ip.to_canonical();
    ensure!(ip.is_unspecified() || ip == hop, "SOCKS5 UDP 中继不匹配");
    Ok(hop)
}

async fn open_udp(req: &UpstreamTarget, dst: SocketAddr) -> Result<(UdpSocket, Option<TcpStream>)> {
    let (sock, control, remote) = match &req.action {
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
            (sock, None, dst)
        }
        RuleAction::Proxy(_) => {
            let route = req.node.as_ref().context("缺少代理节点")?;
            ensure!(!route.is_chain(), "代理链不承载 UDP");
            let proxy = &route.exit;
            ensure!(
                proxy.protocol == ProxyProtocol::Socks5 && proxy.supports_udp,
                "仅支持 SOCKS5 UDP"
            );
            let hop = resolve_proxy_hop(proxy).await?;
            ensure_no_upstream_loop(&req.ctx, dst, hop)?;
            ensure_ipv6_guard(&req.ctx, dst, hop)?;
            let nic = req.nic.as_deref().or(proxy.bind_nic_id.as_deref());
            let mut ctl = dial_raw(&req.ctx, hop, nic, req.nic_missing_policy, req.guard).await?;
            let sock = bind_udp(
                hop,
                ctl.local_addr()?.ip().to_canonical(),
                nic,
                req.nic_missing_policy,
                req.guard,
            )
            .await?;
            let local = canonical(sock.local_addr()?);
            let local_ip = local.ip().to_string();
            let assoc = socks::upstream(&mut ctl, 3, &local_ip, local.port());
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
            (sock, Some(ctl), relay)
        }
        _ => bail!("不支持的 TUN UDP 路由动作"),
    };
    let tuple = OutboundFiveTuple {
        proto: TransportProtocol::Udp,
        local: sock.local_addr()?,
        remote,
    };
    req.ctx.loop_guard.register_outbound_socket(tuple);
    Ok((sock, control))
}

/// Where the replies of one UDP session go.
pub(crate) enum UdpReply {
    /// Complete IP packets from the destination back to the app, for the TUN device.
    IpPacket(mpsc::Sender<Vec<u8>>),
    /// Bare payloads; a redirect engine's return path supplies the addressing.
    #[cfg_attr(windows, allow(dead_code))]
    Payload(mpsc::Sender<Vec<u8>>),
}

pub(crate) async fn run_udp(
    req: UpstreamTarget,
    src: SocketAddr,
    idle: Duration,
    mut rx: mpsc::Receiver<Vec<u8>>,
    reply: UdpReply,
) {
    let start = Instant::now();
    let dst = canonical(req.dst);
    let Ok((sock, mut control)) = open_udp(&req, dst).await else {
        req.flow.fail();
        return;
    };
    req.flow
        .set_rtt_ms(start.elapsed().as_millis().min(u32::MAX as u128) as u32);
    let hdr = control.is_some().then(|| wire::header(dst));
    let protection = req.ctx.protection.load_full();
    let proxied = control.is_some();
    let (mut rbuf, mut ctl_buf, mut failed) = (vec![0u8; 65_535], [0u8; 1], false);
    let deadline = tokio::time::sleep(idle);
    tokio::pin!(deadline);
    loop {
        tokio::select! {
            biased;
            res = async {
                match control.as_mut() {
                    Some(ctl) => ctl.read(&mut ctl_buf).await,
                    None => std::future::pending().await,
                }
            } => { failed = !matches!(res, Ok(0)); break; }
            _ = &mut deadline => break,
            maybe = rx.recv() => {
                let Some(data) = maybe else { break; };
                // Port 53 questions get the same checks as Mixed; a refused
                // datagram is dropped, the session stays.
                if dst.port() == 53
                    && req.ctx.loop_guard.check_dns_query(&data, proxied, &protection).is_some()
                {
                    continue;
                }
                let sent = match &hdr {
                    Some(h) => sock.send(&[h.as_slice(), &data].concat()).await,
                    None => sock.send(&data).await,
                };
                if sent.is_err() { failed = true; break; }
                req.flow.add_bytes(data.len() as u64, 0);
                deadline.as_mut().reset(tokio::time::Instant::now() + idle);
            }
            recv = sock.recv(&mut rbuf) => match recv {
                Ok(n) if n > 0 => {
                    let payload = if hdr.is_some() {
                        let Some(f) = wire::Datagram::parse(&rbuf[..n]) else { continue; };
                        if f.target.ip() != Some(dst.ip()) || f.target.port != dst.port() { continue; }
                        f.payload
                    } else { &rbuf[..n] };
                    let payload_len = payload.len() as u64;
                    let delivered = match &reply {
                        UdpReply::IpPacket(tx) => {
                            let Some(pkt) = build_udp_packet(req.dst, src, payload) else {
                                continue;
                            };
                            tx.send(pkt).await
                        }
                        UdpReply::Payload(tx) => tx.send(payload.to_vec()).await,
                    };
                    if delivered.is_err() {
                        break;
                    }
                    req.flow.add_bytes(0, payload_len);
                    deadline.as_mut().reset(tokio::time::Instant::now() + idle);
                }
                Ok(_) => continue,
                Err(_) => { failed = true; break; }
            }
        }
    }
    if failed {
        req.flow.fail();
    } else {
        req.flow.close();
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
}
