//! Resolve only the immediate hop. A proxied target stays in the client's
//! SOCKS5 datagram, including when the target is a remote DNS name.
use super::{Policy, Session, Target};
use crate::mixed::{Blocked, Endpoint};
use crate::nic::{
    bind_tcp_interface_or_fallback, bind_udp_interface_or_fallback, connect_tcp_interface,
    resolve_interface, MEMBER_TIMEOUT,
};
use crate::udp_chain::UdpChain;
use crate::udp_socket::{
    configure_tcp_keepalive, configure_udp_socket, resolve_socks5_relay_host,
    socks5_udp_associate_zero,
};
use crate::upstream::{shadowsocks, socks5, Credentials, UpstreamStream};
use anyhow::{bail, ensure, Context, Result};
use proxyfilter_core::{NicMissingPolicy, ProxyNode, ProxyProtocol, RuleAction, UpstreamRoute};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use tokio::net::{TcpSocket, TcpStream, UdpSocket};

pub(super) enum ProxyRelay {
    Socks5(TcpStream),
    Shadowsocks(shadowsocks::UdpSession),
    Chain(Box<UdpChain>),
    /// Inside a VPN link; replies are framed like a SOCKS5 relay's.
    Vpn(Box<crate::vpn::VpnRelay>),
}

pub(super) struct OpenedProxy {
    /// `None` for a relay inside a VPN link.
    pub socket: Option<UdpSocket>,
    pub relay: ProxyRelay,
    pub upstream_ip: IpAddr,
    pub relay_addr: SocketAddr,
}

/// Open a connected direct UDP socket to `target` with multi-address fallback.
pub(super) async fn open_direct(
    session: &Session,
    policy: &Policy,
    target: &Target,
    action: &RuleAction,
    nic_missing_policy: NicMissingPolicy,
) -> Result<(UdpSocket, SocketAddr)> {
    let candidates = resolve_all(session, policy, &target.host, target.port, None, |ip| {
        policy.permits_resolved(session, target, ip, action)
    })
    .await?;
    let mut last_err = None;
    for direct in candidates {
        match dial_direct(session, direct, action, nic_missing_policy).await {
            Ok(socket) => return Ok((socket, direct)),
            Err(err) => last_err = Some(err),
        }
    }
    Err(last_err.unwrap_or_else(|| anyhow::anyhow!("no address for UDP hop")))
}

async fn dial_direct(
    session: &Session,
    direct: SocketAddr,
    action: &RuleAction,
    nic_missing_policy: NicMissingPolicy,
) -> Result<UdpSocket> {
    let (socket, bound) = match action {
        RuleAction::DirectNic(id) => {
            bind_udp_interface_or_fallback(direct, id, nic_missing_policy).await?
        }
        RuleAction::Direct => {
            let local = match direct {
                SocketAddr::V4(_) => IpAddr::V4(Ipv4Addr::UNSPECIFIED),
                SocketAddr::V6(_) => IpAddr::V6(Ipv6Addr::UNSPECIFIED),
            };
            (UdpSocket::bind((local, 0)).await?, false)
        }
        _ => bail!("UDP requires a usable selected route"),
    };
    configure_udp_socket(&socket);
    session
        .published
        .ctx
        .loop_guard
        .socket_guard(bound)
        .protect(&socket, direct)?;
    socket.connect(direct).await?;
    ensure!(socket.local_addr()? != direct, "UDP socket loop");
    Ok(socket)
}

/// Open a shared SOCKS5 `UDP ASSOCIATE`, Shadowsocks or proxy-chain UDP relay
/// along `route`, trying each address of the entry node.
pub(super) async fn open_proxy(
    session: &Session,
    policy: &Policy,
    target: &Target,
    route: &UpstreamRoute,
    via_nic: Option<&str>,
    nic_missing_policy: NicMissingPolicy,
) -> Result<OpenedProxy> {
    // The only server dialed from here.
    let node = route.entry();
    if node.protocol.is_vpn() {
        ensure!(route.carries_udp(), "UDP requires a usable selected route");
        let link = vpn_link(session, policy, target, route, via_nic, nic_missing_policy).await?;
        return Ok(OpenedProxy {
            socket: None,
            relay: ProxyRelay::Vpn(Box::new(link.relay()?)),
            upstream_ip: link.server.ip(),
            relay_addr: link.server,
        });
    }
    let host = node
        .host
        .strip_prefix('[')
        .and_then(|h| h.strip_suffix(']'))
        .unwrap_or(&node.host);
    let hop = Endpoint::new(host, node.port)?;
    let candidates = resolve_all(session, policy, &hop.host, hop.port, Some(node), |ip| {
        !policy.blocks_ipv6(target, ip)
    })
    .await?;
    let mut last_err = None;
    for upstream in candidates {
        if let Err(err) = check_proxy_target(session, target, upstream) {
            last_err = Some(err);
            continue;
        }
        let attempt = match node.protocol {
            _ if route.is_chain() => {
                via_chain(
                    session,
                    target,
                    route,
                    upstream,
                    via_nic,
                    nic_missing_policy,
                )
                .await
            }
            ProxyProtocol::Socks5 => {
                via_socks(session, target, node, upstream, via_nic, nic_missing_policy)
                    .await
                    .map(|(socket, control, relay_addr)| OpenedProxy {
                        socket: Some(socket),
                        relay: ProxyRelay::Socks5(control),
                        upstream_ip: upstream.ip(),
                        relay_addr,
                    })
            }
            ProxyProtocol::Shadowsocks => {
                via_shadowsocks(session, node, upstream, via_nic, nic_missing_policy)
                    .await
                    .map(|(socket, ss)| OpenedProxy {
                        socket: Some(socket),
                        relay: ProxyRelay::Shadowsocks(ss),
                        upstream_ip: upstream.ip(),
                        relay_addr: upstream,
                    })
            }
            _ => bail!("UDP requires a usable selected route"),
        };
        match attempt {
            Ok(opened) => return Ok(opened),
            Err(err) => last_err = Some(err),
        }
    }
    Err(last_err.unwrap_or_else(|| anyhow::anyhow!("no address for UDP hop")))
}

async fn resolve_all(
    session: &Session,
    policy: &Policy,
    host: &str,
    port: u16,
    node: Option<&ProxyNode>,
    permits: impl Fn(IpAddr) -> bool,
) -> Result<Vec<SocketAddr>> {
    ensure!(port != 0, "invalid UDP destination port");
    let mut candidates = Vec::new();
    let mut rejected = None;
    let addrs = match node {
        Some(node) => crate::dns::resolve_node(node, host, port).await?,
        None => crate::dns::resolve_direct(host, port).await?,
    };
    for addr in addrs.into_iter().take(16) {
        let ip = addr.ip().to_canonical();
        let local = || {
            let (client, listener) = (session.client.ip(), session.listener);
            crate::mixed::port::refuse_local_service(client, listener, ip)
                .filter(|_| node.is_none())
        };
        if let Some(reason) = session.loop_check(&ip.to_string(), port).or_else(local) {
            rejected = Some(Blocked(reason));
        } else if policy.invalid_address(ip) || !permits(ip) {
            rejected = Some(Blocked("UDP destination rejected after resolution"));
        } else {
            let candidate = SocketAddr::new(ip, port);
            if !candidates.contains(&candidate) {
                candidates.push(candidate);
            }
        }
    }
    if candidates.is_empty() {
        return Err(rejected.context("no address for UDP hop")?.into());
    }
    Ok(candidates)
}

/// The session of a route that starts at a VPN node.
async fn vpn_link(
    session: &Session,
    policy: &Policy,
    target: &Target,
    route: &UpstreamRoute,
    via_nic: Option<&str>,
    nic_missing_policy: NicMissingPolicy,
) -> Result<crate::vpn::Link> {
    let loop_guard = &session.published.ctx.loop_guard;
    crate::vpn::Egress {
        loop_guard,
        outbound: loop_guard.socket_guard(false),
        nic: via_nic,
        nic_missing_policy,
    }
    .open(route, |server| {
        if policy.blocks_ipv6(target, server.ip()) {
            return Err(Blocked("UDP destination rejected after resolution").into());
        }
        check_proxy_target(session, target, server)
    })
    .await
}

/// The address the exit node's own DNS gives for `target`, asked through the
/// route over TCP. None when the node leaves names to itself.
pub(super) async fn through_node(
    session: &Session,
    policy: &Policy,
    target: &Target,
    route: &UpstreamRoute,
    via_nic: Option<&str>,
    nic_missing_policy: NicMissingPolicy,
) -> Result<Option<IpAddr>> {
    let node = route.entry();
    if node.protocol.is_vpn() {
        let link = vpn_link(session, policy, target, route, via_nic, nic_missing_policy).await?;
        return crate::dns::resolve_through(&route.exit, &target.host, |host, port| {
            let link = &link;
            async move { link.connect_route(route, &host, port).await }
        })
        .await;
    }
    let host = node
        .host
        .strip_prefix('[')
        .and_then(|h| h.strip_suffix(']'))
        .unwrap_or(&node.host);
    let hop = Endpoint::new(host, node.port)?;
    let hop = &hop;
    crate::dns::resolve_through(&route.exit, &target.host, |host, port| async move {
        let candidates = resolve_all(session, policy, &hop.host, hop.port, Some(node), |ip| {
            !policy.blocks_ipv6(target, ip)
        })
        .await?;
        let guard = &session.published.ctx.loop_guard;
        let mut last_err = None;
        for upstream in candidates {
            if let Err(err) = check_proxy_target(session, target, upstream) {
                last_err = Some(err);
                continue;
            }
            let connected = match via_nic.or(node.bind_nic_id.as_deref()) {
                // A set of adapters fails over here as it does for the flow.
                Some(id) => {
                    let prepare = |socket: &TcpSocket, bound: bool| {
                        Ok(guard.socket_guard(bound).protect(socket, upstream)?)
                    };
                    match connect_tcp_interface(
                        upstream,
                        id,
                        nic_missing_policy,
                        MEMBER_TIMEOUT,
                        prepare,
                    )
                    .await
                    {
                        Ok(Ok(stream)) => stream,
                        Ok(Err(err)) => {
                            last_err = Some(err.into());
                            continue;
                        }
                        Err(err) => {
                            last_err = Some(err);
                            continue;
                        }
                    }
                }
                None => {
                    let tcp = match if upstream.is_ipv4() {
                        TcpSocket::new_v4()
                    } else {
                        TcpSocket::new_v6()
                    } {
                        Ok(tcp) => tcp,
                        Err(err) => {
                            last_err = Some(err.into());
                            continue;
                        }
                    };
                    if let Err(err) = guard.socket_guard(false).protect(&tcp, upstream) {
                        last_err = Some(err.into());
                        continue;
                    }
                    match tcp.connect(upstream).await {
                        Ok(stream) => stream,
                        Err(err) => {
                            last_err = Some(err.into());
                            continue;
                        }
                    }
                }
            };
            let stream = match UpstreamStream::new(connected) {
                Ok(stream) => stream,
                Err(err) => {
                    last_err = Some(err.into());
                    continue;
                }
            };
            match crate::chain::connect_route(stream, route, &host, port).await {
                Ok(tunneled) => return Ok(tunneled),
                Err(err) => last_err = Some(err),
            }
        }
        Err(last_err.unwrap_or_else(|| anyhow::anyhow!("no address for UDP hop")))
    })
    .await
}

pub(super) fn check_proxy_target(
    session: &Session,
    target: &Target,
    upstream: SocketAddr,
) -> Result<()> {
    Blocked::check(session.published.ctx.loop_guard.check_upstream_loop(
        &target.host,
        target.port,
        &upstream.ip().to_string(),
        upstream.port(),
    ))
}

async fn via_shadowsocks(
    session: &Session,
    node: &ProxyNode,
    upstream: SocketAddr,
    via_nic: Option<&str>,
    nic_missing_policy: NicMissingPolicy,
) -> Result<(UdpSocket, shadowsocks::UdpSession)> {
    let ss = shadowsocks::UdpSession::from_node(node)?;
    let nic = via_nic.or(node.bind_nic_id.as_deref());
    let (socket, bound) = match nic {
        Some(id) => bind_udp_interface_or_fallback(upstream, id, nic_missing_policy).await?,
        None => {
            let local = match upstream {
                SocketAddr::V4(_) => IpAddr::V4(Ipv4Addr::UNSPECIFIED),
                SocketAddr::V6(_) => IpAddr::V6(Ipv6Addr::UNSPECIFIED),
            };
            (UdpSocket::bind((local, 0)).await?, false)
        }
    };
    configure_udp_socket(&socket);
    let rules = session.published.ctx.rules.snapshot();
    session
        .published
        .ctx
        .loop_guard
        .before_local_dial(&rules, upstream, (0, ""))
        .await;
    let guard = &session.published.ctx.loop_guard;
    guard.socket_guard(bound).protect(&socket, upstream)?;
    socket.connect(upstream).await?;
    ensure!(socket.local_addr()? != upstream, "UDP socket loop");
    guard.record_server(node, upstream.ip());
    Ok((socket, ss))
}

/// One control connection to the entry, bound and guarded like any other.
async fn dial_entry(
    session: &Session,
    upstream: SocketAddr,
    nic: Option<&str>,
    nic_missing_policy: NicMissingPolicy,
) -> Result<TcpStream> {
    let tcp = if upstream.is_ipv4() {
        TcpSocket::new_v4()?
    } else {
        TcpSocket::new_v6()?
    };
    let bound = if let Some(id) = nic {
        bind_tcp_interface_or_fallback(&tcp, upstream, id, nic_missing_policy).await?
    } else {
        false
    };
    let rules = session.published.ctx.rules.snapshot();
    session
        .published
        .ctx
        .loop_guard
        .before_local_dial(&rules, upstream, (0, ""))
        .await;
    let guard = &session.published.ctx.loop_guard;
    guard.socket_guard(bound).protect(&tcp, upstream)?;
    let control = tcp.connect(upstream).await?;
    configure_tcp_keepalive(&control);
    Ok(control)
}

async fn via_chain(
    session: &Session,
    target: &Target,
    route: &UpstreamRoute,
    upstream: SocketAddr,
    via_nic: Option<&str>,
    nic_missing_policy: NicMissingPolicy,
) -> Result<OpenedProxy> {
    let entry = route.entry();
    // Every control connection and the datagrams leave the same way.
    let nic = match via_nic.or(entry.bind_nic_id.as_deref()) {
        Some(id) => Some(resolve_interface(upstream, id).await),
        None => None,
    };
    let nic = nic.as_deref();
    let (chain, relay) = UdpChain::connect(route, upstream, || {
        dial_entry(session, upstream, nic, nic_missing_policy)
    })
    .await?;
    Blocked::check(session.loop_check(&relay.ip().to_string(), relay.port()))?;
    let (socket, bound) = match nic {
        Some(id) => bind_udp_interface_or_fallback(relay, id, nic_missing_policy).await?,
        None => {
            let local = match relay {
                SocketAddr::V4(_) => IpAddr::V4(Ipv4Addr::UNSPECIFIED),
                SocketAddr::V6(_) => IpAddr::V6(Ipv6Addr::UNSPECIFIED),
            };
            (UdpSocket::bind((local, 0)).await?, false)
        }
    };
    configure_udp_socket(&socket);
    check_proxy_target(session, target, relay)?;
    let guard = &session.published.ctx.loop_guard;
    guard.socket_guard(bound).protect(&socket, relay)?;
    socket.connect(relay).await?;
    ensure!(socket.local_addr()? != relay, "SOCKS5 UDP socket loop");
    guard.record_server(entry, upstream.ip());
    Ok(OpenedProxy {
        socket: Some(socket),
        relay: ProxyRelay::Chain(Box::new(chain)),
        upstream_ip: upstream.ip(),
        relay_addr: relay,
    })
}

async fn via_socks(
    session: &Session,
    target: &Target,
    node: &ProxyNode,
    upstream: SocketAddr,
    via_nic: Option<&str>,
    nic_missing_policy: NicMissingPolicy,
) -> Result<(UdpSocket, TcpStream, SocketAddr)> {
    // A rule-level egress override wins over the node's own binding.
    let nic = match via_nic.or(node.bind_nic_id.as_deref()) {
        // The control connection and the relay socket must leave the same way.
        Some(id) => Some(resolve_interface(upstream, id).await),
        None => None,
    };
    let nic = nic.as_deref();
    let mut control = dial_entry(session, upstream, nic, nic_missing_policy).await?;
    let guard = &session.published.ctx.loop_guard;
    let (socket, bound) = if let Some(id) = nic {
        bind_udp_interface_or_fallback(upstream, id, nic_missing_policy).await?
    } else {
        (
            UdpSocket::bind((control.local_addr()?.ip().to_canonical(), 0)).await?,
            false,
        )
    };
    configure_udp_socket(&socket);
    let local = socket.local_addr()?;
    let (host, port) = socks5::request(
        &mut control,
        Credentials::of(node),
        socks5::UDP_ASSOCIATE,
        socks5_udp_associate_zero(upstream),
        0,
    )
    .await?;
    ensure!(port != 0, "SOCKS5 returned an invalid UDP port");
    let ip = resolve_socks5_relay_host(&host, &node.host, upstream.ip())?;
    Blocked::check(session.loop_check(&ip.to_string(), port))?;
    let relay = SocketAddr::new(ip, port);
    ensure!(local != relay, "SOCKS5 UDP socket loop");
    check_proxy_target(session, target, relay)?;
    guard.socket_guard(bound).protect(&socket, relay)?;
    socket.connect(relay).await?;
    guard.record_server(node, upstream.ip());
    Ok((socket, control, relay))
}
