//! Multi-hop upstream handshakes shared by every engine. The local socket is
//! connected to a chain's entry; each step asks the current proxy to open a
//! tunnel to the next hop, so later hops are reached (and their names
//! resolved) by the proxy in front of them, never locally.
use anyhow::{bail, ensure, Context, Result};
use proxyfilter_core::{ProxyNode, ProxyProtocol, UpstreamRoute};
use std::net::IpAddr;
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

/// Budget for one hop's handshake, matching the single-node dial timeout.
pub const HOP_TIMEOUT: Duration = Duration::from_secs(15);
/// Largest HTTP CONNECT response head accepted from a hop.
pub const MAX_HTTP_HEAD: usize = 8 * 1024;

/// Host as typed in a node, without IPv6 brackets.
pub fn bare_host(host: &str) -> &str {
    host.strip_prefix('[')
        .and_then(|h| h.strip_suffix(']'))
        .unwrap_or(host)
}

/// Hops a route can use: no credentials, a TCP tunnel protocol and a port.
pub fn check_route(route: &UpstreamRoute) -> Result<()> {
    for node in route.via.iter().chain(std::iter::once(&route.exit)) {
        ensure!(
            node.username.is_none() && node.password.is_none(),
            "authenticated upstream unsupported"
        );
        ensure!(
            matches!(node.protocol, ProxyProtocol::Http | ProxyProtocol::Socks5),
            "unsupported upstream protocol"
        );
        ensure!(node.port != 0, "missing upstream port");
    }
    Ok(())
}

/// Walk a stream that is connected to `route.entry()` through every front
/// hop until it reaches the exit node. The caller then runs the exit's own
/// handshake to the destination. A route with no front hops is a no-op.
pub async fn reach_exit<S>(stream: &mut S, route: &UpstreamRoute) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let mut current = route.entry();
    for next in route.onward() {
        tunnel(stream, current, bare_host(&next.host), next.port).await?;
        current = next;
    }
    Ok(())
}

/// Ask the proxy `via`, already connected on `stream`, to open a TCP tunnel to
/// `host:port`, within [`HOP_TIMEOUT`].
pub async fn tunnel<S>(stream: &mut S, via: &ProxyNode, host: &str, port: u16) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let step = async {
        match via.protocol {
            ProxyProtocol::Http => http_connect(stream, host, port).await,
            ProxyProtocol::Socks5 => socks5_connect(stream, host, port).await,
            _ => bail!("unsupported upstream protocol"),
        }
    };
    tokio::time::timeout(HOP_TIMEOUT, step)
        .await
        .context("proxy chain hop timed out")?
}

async fn http_connect<S>(stream: &mut S, host: &str, port: u16) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let authority = if host.contains(':') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    };
    let request = format!("CONNECT {authority} HTTP/1.1\r\nHost: {authority}\r\n\r\n");
    stream.write_all(request.as_bytes()).await?;
    stream.flush().await?;
    // Skip HTTP 100/102/103 interim informational responses before the final status line.
    let mut head = Vec::with_capacity(256);
    let mut byte = [0u8; 1];
    let code = {
        let mut attempts = 0usize;
        loop {
            head.clear();
            while !head.ends_with(b"\r\n\r\n") {
                ensure!(head.len() < MAX_HTTP_HEAD, "HTTP proxy response too large");
                stream.read_exact(&mut byte).await?;
                head.push(byte[0]);
            }
            let status = head.split(|b| *b == b'\n').next().unwrap_or_default();
            let status = std::str::from_utf8(status).context("invalid HTTP status line")?;
            let mut parts = status.trim_end().splitn(3, ' ');
            ensure!(
                matches!(parts.next(), Some("HTTP/1.0" | "HTTP/1.1")),
                "invalid upstream HTTP version"
            );
            let code = parts.next().context("missing HTTP status")?;
            if matches!(code, "100" | "102" | "103") && attempts < 4 {
                attempts += 1;
                continue;
            }
            break code;
        }
    };
    ensure!(
        code.len() == 3 && code.starts_with('2') && code.bytes().all(|c| c.is_ascii_digit()),
        "HTTP proxy rejected CONNECT"
    );
    Ok(())
}

async fn socks5_connect<S>(stream: &mut S, host: &str, port: u16) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let mut frame = vec![5, 1, 0];
    match host.parse::<IpAddr>() {
        Ok(IpAddr::V4(ip)) => {
            frame.push(1);
            frame.extend_from_slice(&ip.octets());
        }
        Ok(IpAddr::V6(ip)) => {
            frame.push(4);
            frame.extend_from_slice(&ip.octets());
        }
        // Names stay names, so the proxy in front of the next hop resolves them.
        Err(_) => {
            ensure!(!host.is_empty(), "empty SOCKS5 target");
            frame.extend_from_slice(&[3, u8::try_from(host.len())?]);
            frame.extend_from_slice(host.as_bytes());
        }
    }
    frame.extend_from_slice(&port.to_be_bytes());
    stream.write_all(&[5, 1, 0]).await?;
    stream.flush().await?;
    let mut method = [0u8; 2];
    stream.read_exact(&mut method).await?;
    ensure!(method == [5, 0], "SOCKS5 upstream rejected no-auth");
    stream.write_all(&frame).await?;
    stream.flush().await?;
    let mut reply = [0u8; 4];
    stream.read_exact(&mut reply).await?;
    ensure!(reply[0] == 5 && reply[2] == 0, "invalid SOCKS5 reply");
    ensure!(reply[1] == 0, "SOCKS5 upstream refused request");
    let skip = match reply[3] {
        1 => 4,
        4 => 16,
        3 => {
            let mut len = [0u8; 1];
            stream.read_exact(&mut len).await?;
            usize::from(len[0])
        }
        _ => bail!("invalid SOCKS5 reply address"),
    };
    let mut rest = vec![0u8; skip + 2];
    stream.read_exact(&mut rest).await?;
    Ok(())
}
