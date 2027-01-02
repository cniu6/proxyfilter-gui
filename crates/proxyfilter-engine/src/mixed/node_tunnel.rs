//! Open one diagnostic tunnel, through a node or a whole chain, using the same
//! family-specific binding and handshakes as the Mixed relay. No listener,
//! global proxy change or fallback.
use super::Endpoint;
use crate::nic::{connect_tcp_interface, NicFamilyMismatch, NicMissingOrOffline, MEMBER_TIMEOUT};
use crate::{chain, upstream::UpstreamStream, LoopGuard};
use anyhow::{ensure, Result};
use proxyfilter_core::{NicMissingPolicy, UpstreamRoute};
use std::net::{IpAddr, SocketAddr};
use tokio::net::TcpSocket;

/// Connect an IP echo request to `host:443` through a configured upstream only:
/// one node, or every hop of a chain in order.
/// The caller supplies the end-to-end TLS layer and enforces the overall deadline.
pub async fn route_tunnel(
    route: &UpstreamRoute,
    host: &str,
    guard: &LoopGuard,
) -> Result<UpstreamStream> {
    ensure!(chain::check_route(route).is_ok(), "unsupported proxy");
    let target = Endpoint::new(host, 443)?;
    // A later hop is dialed by the proxy in front of it, so only its written
    // address can be checked against this program's own listeners.
    ensure!(
        !route
            .onward()
            .any(|hop| guard.targets_listener(chain::bare_host(&hop.host), hop.port)),
        "chain hop points back at a listener"
    );
    let node = route.entry();
    if node.protocol.is_vpn() {
        return vpn_tunnel(route, &target.host, target.port, guard)
            .await
            .map(|(stream, _)| stream);
    }
    let upstream = Endpoint::new(crate::chain::bare_host(&node.host), node.port)?;
    let addrs = crate::dns::resolve_node(node, &upstream.host, upstream.port).await?;
    for address in addrs.into_iter().take(16) {
        let address = SocketAddr::new(address.ip().to_canonical(), address.port());
        if address.ip().is_multicast()
            || address.ip().is_unspecified()
            || guard.targets_listener(&address.ip().to_string(), address.port())
        {
            continue;
        }
        let prepare = |socket: &TcpSocket, bound: bool| {
            Ok(guard.socket_guard(bound).protect(socket, address)?)
        };
        let connected = if let Some(id) = &node.bind_nic_id {
            let policy = NicMissingPolicy::Block;
            match connect_tcp_interface(address, id, policy, MEMBER_TIMEOUT, prepare).await {
                Ok(connected) => connected,
                Err(err) if err.is::<NicMissingOrOffline>() => continue,
                Err(err) if err.is::<NicFamilyMismatch>() => continue,
                Err(err) => return Err(err),
            }
        } else {
            let socket = if address.is_ipv4() {
                TcpSocket::new_v4()?
            } else {
                TcpSocket::new_v6()?
            };
            prepare(&socket, false)?;
            socket.connect(address).await
        };
        let Ok(stream) = connected else {
            continue;
        };
        let stream = chain::connect_route(
            UpstreamStream::new(stream)?,
            route,
            &target.host,
            target.port,
        )
        .await?;
        guard.record_server(node, address.ip());
        return Ok(stream);
    }
    anyhow::bail!("no usable proxy address")
}

/// Open `host:port` through a route that starts at a VPN node, signing in when
/// needed. Also says which server address carries it.
pub async fn vpn_tunnel(
    route: &UpstreamRoute,
    host: &str,
    port: u16,
    guard: &LoopGuard,
) -> Result<(UpstreamStream, IpAddr)> {
    let link = vpn_link(route, guard).await?;
    let stream = link.connect_route(route, host, port).await?;
    Ok((stream, link.server.ip()))
}

/// Sign in to the VPN node `route` starts at; the server address reached.
pub async fn vpn_sign_in(route: &UpstreamRoute, guard: &LoopGuard) -> Result<IpAddr> {
    Ok(vpn_link(route, guard).await?.server.ip())
}

pub(crate) async fn vpn_link(route: &UpstreamRoute, guard: &LoopGuard) -> Result<crate::vpn::Link> {
    ensure!(route.entry().protocol.is_vpn(), "not a VPN node");
    ensure!(
        !route
            .onward()
            .any(|hop| guard.targets_listener(chain::bare_host(&hop.host), hop.port)),
        "chain hop points back at a listener"
    );
    crate::vpn::Egress {
        loop_guard: guard,
        outbound: guard.socket_guard(false),
        nic: None,
        nic_missing_policy: NicMissingPolicy::Block,
    }
    .open(route, |server| {
        ensure!(
            !guard.targets_listener(&server.ip().to_string(), server.port()),
            "proxy points back at a listener"
        );
        Ok(())
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use proxyfilter_core::{ProxyNode, ProxyProtocol};
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpListener,
    };
    #[tokio::test]
    async fn endpoint_is_tunneled_and_a_missing_adapter_cannot_fall_back() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut node = ProxyNode {
            ipsec_psk: None,
            id: "demo".into(),
            name: "demo".into(),
            host: "127.0.0.1".into(),
            port: listener.local_addr().unwrap().port(),
            protocol: ProxyProtocol::Http,
            bind_nic_id: Some("missing-fixture".into()),
            dns: Vec::new(),
            username: None,
            password: None,
            cipher: None,
            tls_skip_verify: false,
            supports_udp: false,
            tags: vec![],
            healthy: false,
            latency_ms: None,
        };
        let guard = LoopGuard::new();
        assert!(
            route_tunnel(&UpstreamRoute::direct(node.clone()), "echo.invalid", &guard)
                .await
                .is_err()
        );
        assert!(
            tokio::time::timeout(std::time::Duration::from_millis(50), listener.accept())
                .await
                .is_err()
        );
        node.bind_nic_id = None;
        let peer = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut bytes = Vec::new();
            while !bytes.ends_with(b"\r\n\r\n") {
                bytes.push(stream.read_u8().await.unwrap());
                assert!(bytes.len() < 512);
            }
            assert!(bytes.starts_with(b"CONNECT echo.invalid:443 HTTP/1.1\r\n"));
            stream
                .write_all(b"HTTP/1.1 200 OK\r\n\r\nready")
                .await
                .unwrap();
        });
        let mut tunnel = route_tunnel(&UpstreamRoute::direct(node.clone()), "echo.invalid", &guard)
            .await
            .unwrap();
        let mut bytes = [0; 5];
        tunnel.read_exact(&mut bytes).await.unwrap();
        assert_eq!(&bytes, b"ready");
        peer.await.unwrap();
    }

    #[tokio::test]
    async fn a_chain_reaches_the_echo_through_every_hop_in_order() {
        async fn head(stream: &mut tokio::net::TcpStream) -> String {
            let mut bytes = Vec::new();
            while !bytes.ends_with(b"\r\n\r\n") {
                bytes.push(stream.read_u8().await.unwrap());
                assert!(bytes.len() < 512);
            }
            String::from_utf8(bytes).unwrap()
        }
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let hop = |id: &str, host: &str, port| ProxyNode {
            ipsec_psk: None,
            id: id.into(),
            name: id.into(),
            host: host.into(),
            port,
            protocol: ProxyProtocol::Http,
            bind_nic_id: None,
            dns: Vec::new(),
            username: None,
            password: None,
            cipher: None,
            tls_skip_verify: false,
            supports_udp: false,
            tags: vec![],
            healthy: false,
            latency_ms: None,
        };
        let entry = hop("a", "127.0.0.1", listener.local_addr().unwrap().port());
        // The second hop is only ever named to the first one.
        let route = UpstreamRoute {
            via: vec![entry],
            exit: hop("b", "exit.invalid", 8080),
        };
        let peer = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut asked = Vec::new();
            for reply in [
                &b"HTTP/1.1 200 OK\r\n\r\n"[..],
                b"HTTP/1.1 200 OK\r\n\r\nready",
            ] {
                asked.push(head(&mut stream).await);
                stream.write_all(reply).await.unwrap();
            }
            asked
        });
        let mut tunnel = route_tunnel(&route, "echo.invalid", &LoopGuard::new())
            .await
            .unwrap();
        let mut bytes = [0; 5];
        tunnel.read_exact(&mut bytes).await.unwrap();
        assert_eq!(&bytes, b"ready");
        let asked = peer.await.unwrap();
        assert!(asked[0].starts_with("CONNECT exit.invalid:8080 "));
        assert!(asked[1].starts_with("CONNECT echo.invalid:443 "));
    }
}
