//! Resolve only the immediate hop. A proxied target stays in the client's
//! SOCKS5 datagram, including when the target is a remote DNS name.
use super::{Policy, Session, Target};
use crate::mixed::socks;
use crate::nic::{bind_tcp_interface, bind_udp_interface};
use anyhow::{ensure, Context, Result};
use proxyfiter_core::{ProxyNode, RuleAction};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use tokio::net::{lookup_host, TcpSocket, TcpStream, UdpSocket};

pub(super) async fn open(
    session: &Session,
    policy: &Policy,
    target: &Target,
    action: &RuleAction,
    node: Option<&ProxyNode>,
) -> Result<(UdpSocket, Option<TcpStream>)> {
    if let Some(node) = node {
        let upstream = resolve(session, &node.host, node.port).await?;
        ensure!(!policy.blocks_ipv6(target, upstream), "UDP IPv6 protection");
        check_proxy_target(session, target, upstream)?;
        return via_socks(session, target, node, upstream).await;
    }
    let direct = resolve(session, &target.host, target.port).await?;
    ensure!(
        policy.permits_resolved(session, target, direct.ip(), action),
        "resolved UDP policy mismatch"
    );
    let socket = match action {
        RuleAction::DirectNic(id) => bind_udp_interface(direct, id).await?,
        RuleAction::Direct => {
            let local = match direct {
                SocketAddr::V4(_) => IpAddr::V4(Ipv4Addr::UNSPECIFIED),
                SocketAddr::V6(_) => IpAddr::V6(Ipv6Addr::UNSPECIFIED),
            };
            UdpSocket::bind((local, 0)).await?
        }
        _ => anyhow::bail!("UDP requires a usable selected route"),
    };
    socket.connect(direct).await?;
    ensure!(socket.local_addr()? != direct, "UDP socket loop");
    Ok((socket, None))
}

async fn resolve(session: &Session, host: &str, port: u16) -> Result<SocketAddr> {
    ensure!(port != 0, "invalid UDP destination port");
    let addr = lookup_host((host, port))
        .await?
        .next()
        .context("no address for UDP hop")?;
    let ip = addr.ip().to_canonical();
    ensure!(
        !ip.is_multicast() && !ip.is_unspecified() && ip != Ipv4Addr::BROADCAST,
        "UDP hop must be unicast"
    );
    if let Some(reason) = session.loop_check(&ip.to_string(), port) {
        anyhow::bail!(reason);
    }
    Ok(SocketAddr::new(ip, port))
}

fn check_proxy_target(session: &Session, target: &Target, upstream: SocketAddr) -> Result<()> {
    if let Some(reason) = session.ctx.loop_guard.check_upstream_loop(
        &target.host,
        target.port,
        &upstream.ip().to_string(),
        upstream.port(),
    ) {
        anyhow::bail!(reason);
    }
    Ok(())
}

async fn via_socks(
    session: &Session,
    target: &Target,
    node: &ProxyNode,
    upstream: SocketAddr,
) -> Result<(UdpSocket, Option<TcpStream>)> {
    let tcp = if upstream.is_ipv4() {
        TcpSocket::new_v4()?
    } else {
        TcpSocket::new_v6()?
    };
    if let Some(id) = &node.bind_nic_id {
        bind_tcp_interface(&tcp, upstream, id).await?;
    }
    let mut control = tcp.connect(upstream).await?;
    let socket = if let Some(id) = &node.bind_nic_id {
        bind_udp_interface(upstream, id).await?
    } else {
        UdpSocket::bind((control.local_addr()?.ip(), 0)).await?
    };
    let local = socket.local_addr()?;
    let (host, port) =
        socks::upstream(&mut control, 3, &local.ip().to_string(), local.port()).await?;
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
    if let Some(reason) = session.loop_check(&ip.to_string(), port) {
        anyhow::bail!(reason);
    }
    let relay = SocketAddr::new(ip, port);
    ensure!(local != relay, "SOCKS5 UDP socket loop");
    check_proxy_target(session, target, relay)?;
    socket.connect(relay).await?;
    Ok((socket, Some(control)))
}
