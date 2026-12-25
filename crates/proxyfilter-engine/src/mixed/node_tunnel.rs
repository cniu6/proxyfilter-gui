//! Open one diagnostic tunnel using the same family-specific binding and
//! handshakes as the Mixed relay. No listener, global proxy change or fallback.
use super::Endpoint;
use crate::nic::{connect_tcp_interface, NicFamilyMismatch, NicMissingOrOffline, MEMBER_TIMEOUT};
use crate::{chain, upstream::UpstreamStream, LoopGuard};
use anyhow::{ensure, Result};
use proxyfilter_core::{NicMissingPolicy, ProxyNode, UpstreamRoute};
use std::net::SocketAddr;
use tokio::net::TcpSocket;

/// Connect an IP echo request to `host:443` through a configured upstream only.
/// The caller supplies the end-to-end TLS layer and enforces the overall deadline.
pub async fn node_tunnel(
    node: &ProxyNode,
    host: &str,
    guard: &LoopGuard,
) -> Result<UpstreamStream> {
    let route = UpstreamRoute::direct(node.clone());
    ensure!(chain::check_route(&route).is_ok(), "unsupported proxy");
    let target = Endpoint::new(host, 443)?;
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
        let stream = chain::tunnel(
            UpstreamStream::new(stream)?,
            node,
            &target.host,
            target.port,
        )
        .await?;
        guard.record_server(node, address.ip());
        return Ok(stream);
    }
    anyhow::bail!("no usable proxy address")
}

#[cfg(test)]
mod tests {
    use super::*;
    use proxyfilter_core::ProxyProtocol;
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpListener,
    };
    #[tokio::test]
    async fn endpoint_is_tunneled_and_a_missing_adapter_cannot_fall_back() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut node = ProxyNode {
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
        assert!(node_tunnel(&node, "echo.invalid", &guard).await.is_err());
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
        let mut tunnel = node_tunnel(&node, "echo.invalid", &guard).await.unwrap();
        let mut bytes = [0; 5];
        tunnel.read_exact(&mut bytes).await.unwrap();
        assert_eq!(&bytes, b"ready");
        peer.await.unwrap();
    }
}
