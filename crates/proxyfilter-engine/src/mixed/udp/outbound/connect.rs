//! Resolve only the immediate hop. A proxied target stays in the client's
//! SOCKS5 datagram, including when the target is a remote DNS name.
use super::{Policy, Session, Target};
use crate::mixed::{Blocked, Endpoint};
use crate::nic::{
    bind_tcp_interface_or_fallback, bind_udp_interface_or_fallback, connect_tcp_interface,
    resolve_interface, MEMBER_TIMEOUT,
};
use crate::udp_chain::UdpChain;
use crate::upstream::{shadowsocks, socks5, Credentials, UpstreamStream};
use anyhow::{bail, ensure, Context, Result};
use proxyfilter_core::{NicMissingPolicy, ProxyNode, ProxyProtocol, RuleAction, UpstreamRoute};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use tokio::net::{TcpSocket, TcpStream, UdpSocket};

pub(super) enum Relay {
    Direct,
    Socks5(TcpStream),
    Shadowsocks(shadowsocks::UdpSession),
    Chain(Box<UdpChain>),
}

pub(super) async fn open(
    session: &Session,
    policy: &Policy,
    target: &Target,
    action: &RuleAction,
    route: Option<&UpstreamRoute>,
    via_nic: Option<&str>,
    nic_missing_policy: NicMissingPolicy,
) -> Result<(UdpSocket, Relay)> {
    if let Some(route) = route {
        // The only server dialed from here.
        let node = route.entry();
        let host = node
            .host
            .strip_prefix('[')
            .and_then(|h| h.strip_suffix(']'))
            .unwrap_or(&node.host);
        let hop = Endpoint::new(host, node.port)?;
        let upstream = resolve(session, policy, &hop.host, hop.port, Some(node), |ip| {
            !policy.blocks_ipv6(target, ip)
        })
        .await?;
        check_proxy_target(session, target, upstream)?;
        if route.is_chain() {
            return via_chain(
                session,
                target,
                route,
                upstream,
                via_nic,
                nic_missing_policy,
            )
            .await;
        }
        return match node.protocol {
            ProxyProtocol::Socks5 => {
                let (socket, control) =
                    via_socks(session, target, node, upstream, via_nic, nic_missing_policy).await?;
                Ok((socket, Relay::Socks5(control)))
            }
            ProxyProtocol::Shadowsocks => {
                via_shadowsocks(session, node, upstream, via_nic, nic_missing_policy).await
            }
            _ => bail!("UDP requires a usable selected route"),
        };
    }
    let direct = resolve(session, policy, &target.host, target.port, None, |ip| {
        policy.permits_resolved(session, target, ip, action)
    })
    .await?;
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
        _ => anyhow::bail!("UDP requires a usable selected route"),
    };
    session
        .published
        .ctx
        .loop_guard
        .socket_guard(bound)
        .protect(&socket, direct)?;
    socket.connect(direct).await?;
    ensure!(socket.local_addr()? != direct, "UDP socket loop");
    Ok((socket, Relay::Direct))
}

async fn resolve(
    session: &Session,
    policy: &Policy,
    host: &str,
    port: u16,
    node: Option<&ProxyNode>,
    permits: impl Fn(IpAddr) -> bool,
) -> Result<SocketAddr> {
    ensure!(port != 0, "invalid UDP destination port");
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
            return Ok(SocketAddr::new(ip, port));
        }
    }
    Err(rejected.context("no address for UDP hop")?.into())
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
    let host = node
        .host
        .strip_prefix('[')
        .and_then(|h| h.strip_suffix(']'))
        .unwrap_or(&node.host);
    let hop = Endpoint::new(host, node.port)?;
    let hop = &hop;
    crate::dns::resolve_through(&route.exit, &target.host, |host, port| async move {
        let upstream = resolve(session, policy, &hop.host, hop.port, Some(node), |ip| {
            !policy.blocks_ipv6(target, ip)
        })
        .await?;
        check_proxy_target(session, target, upstream)?;
        let guard = &session.published.ctx.loop_guard;
        let connected = match via_nic.or(node.bind_nic_id.as_deref()) {
            // A set of adapters fails over here as it does for the flow.
            Some(id) => {
                let prepare = |socket: &TcpSocket, bound: bool| {
                    Ok(guard.socket_guard(bound).protect(socket, upstream)?)
                };
                connect_tcp_interface(upstream, id, nic_missing_policy, MEMBER_TIMEOUT, prepare)
                    .await??
            }
            None => {
                let tcp = if upstream.is_ipv4() {
                    TcpSocket::new_v4()?
                } else {
                    TcpSocket::new_v6()?
                };
                guard.socket_guard(false).protect(&tcp, upstream)?;
                tcp.connect(upstream).await?
            }
        };
        let stream = UpstreamStream::new(connected)?;
        crate::chain::connect_route(stream, route, &host, port).await
    })
    .await
}

fn check_proxy_target(session: &Session, target: &Target, upstream: SocketAddr) -> Result<()> {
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
) -> Result<(UdpSocket, Relay)> {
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
    Ok((socket, Relay::Shadowsocks(ss)))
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
    Ok(tcp.connect(upstream).await?)
}

async fn via_chain(
    session: &Session,
    target: &Target,
    route: &UpstreamRoute,
    upstream: SocketAddr,
    via_nic: Option<&str>,
    nic_missing_policy: NicMissingPolicy,
) -> Result<(UdpSocket, Relay)> {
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
    check_proxy_target(session, target, relay)?;
    let guard = &session.published.ctx.loop_guard;
    guard.socket_guard(bound).protect(&socket, relay)?;
    socket.connect(relay).await?;
    ensure!(socket.local_addr()? != relay, "SOCKS5 UDP socket loop");
    guard.record_server(entry, upstream.ip());
    Ok((socket, Relay::Chain(Box::new(chain))))
}

async fn via_socks(
    session: &Session,
    target: &Target,
    node: &ProxyNode,
    upstream: SocketAddr,
    via_nic: Option<&str>,
    nic_missing_policy: NicMissingPolicy,
) -> Result<(UdpSocket, TcpStream)> {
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
            UdpSocket::bind((control.local_addr()?.ip(), 0)).await?,
            false,
        )
    };
    let local = socket.local_addr()?;
    let (host, port) = socks5::request(
        &mut control,
        Credentials::of(node),
        socks5::UDP_ASSOCIATE,
        &local.ip().to_string(),
        local.port(),
    )
    .await?;
    ensure!(port != 0, "SOCKS5 returned an invalid UDP port");
    // Unspecified BND.ADDR is commonly returned by wildcard listeners. Do not
    // allow a control peer to redirect datagrams to unrelated third parties.
    let ip = if host.eq_ignore_ascii_case(&node.host) {
        upstream.ip()
    } else {
        let ip = host
            .parse::<IpAddr>()
            .context("unsupported SOCKS5 UDP relay hostname")?
            .to_canonical();
        ensure!(
            ip.is_unspecified() || ip == upstream.ip(),
            "unexpected SOCKS5 UDP relay host"
        );
        upstream.ip()
    };
    Blocked::check(session.loop_check(&ip.to_string(), port))?;
    let relay = SocketAddr::new(ip, port);
    ensure!(local != relay, "SOCKS5 UDP socket loop");
    check_proxy_target(session, target, relay)?;
    guard.socket_guard(bound).protect(&socket, relay)?;
    socket.connect(relay).await?;
    guard.record_server(node, upstream.ip());
    Ok((socket, control))
}
