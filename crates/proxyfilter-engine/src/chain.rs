//! Multi-hop upstream handshakes shared by every engine. The local socket is
//! connected to a chain's entry; each step asks the current proxy to open a
//! tunnel to the next hop, so later hops are reached (and their names
//! resolved) by the proxy in front of them, never locally.
//!
//! A hop can also change the transport for what follows it: an HTTPS hop wraps
//! the stream in TLS before speaking HTTP CONNECT, and a Shadowsocks hop frames
//! everything after it in AEAD chunks. Because of that every step consumes the
//! stream and returns the stream to use next.
use crate::upstream::{http, shadowsocks, socks4, socks5, tls, Credentials, UpstreamStream};
use anyhow::{bail, ensure, Context, Result};
use proxyfilter_core::{ProxyNode, ProxyProtocol, UpstreamRoute};
use std::time::Duration;

/// Budget for one hop's handshake, matching the single-node dial timeout.
pub const HOP_TIMEOUT: Duration = Duration::from_secs(15);
/// Host as typed in a node, without IPv6 brackets.
pub fn bare_host(host: &str) -> &str {
    host.strip_prefix('[')
        .and_then(|h| h.strip_suffix(']'))
        .unwrap_or(host)
}

/// Hops a route can use: a TCP tunnel protocol, a port, and a consistent
/// combination of credentials, cipher and TLS options.
pub fn check_route(route: &UpstreamRoute) -> Result<()> {
    for node in route.via.iter().chain(std::iter::once(&route.exit)) {
        ensure!(
            node.protocol.supports_mixed_tcp(),
            "unsupported upstream protocol"
        );
        let host = bare_host(&node.host);
        ensure!(
            !host.is_empty()
                && host.bytes().all(
                    |b| b.is_ascii_graphic() && !matches!(b, b'/' | b'\\' | b'@' | b'?' | b'#')
                ),
            "invalid upstream host"
        );
        ensure!(node.port != 0, "missing upstream port");
        ensure!(
            node.auth_issue().is_none(),
            "invalid upstream authentication settings"
        );
    }
    ensure!(
        route.onward().all(|node| !node.protocol.is_vpn()),
        "VPN 节点只能放在代理链的第一跳"
    );
    Ok(())
}

/// Walk a stream that is connected to `route.entry()` through every front
/// hop until it is a tunnel to the exit node's own address. The caller then
/// runs the exit's handshake with [`tunnel_with_tls_fragment`] (using
/// [`exit_tls_fragment_flags`]). A route with no front hops returns the stream
/// unchanged.
pub async fn reach_exit(
    mut stream: UpstreamStream,
    route: &UpstreamRoute,
) -> Result<UpstreamStream> {
    let mut current = route.entry();
    let mut prev_fragment = false;
    for next in route.onward() {
        let split_before = prev_fragment && current.protocol.uses_tls();
        stream = tunnel_with_tls_fragment(
            stream,
            current,
            bare_host(&next.host),
            next.port,
            split_before,
        )
        .await?;
        prev_fragment = next_tls_fragment(prev_fragment, current);
        current = next;
    }
    Ok(stream)
}

/// Update whether subsequent outgoing TLS ClientHello handshakes travel in
/// plaintext behind a hop that requested TCP segmentation. Encrypting and VPN
/// hops shield payloads from links before them, so the flag resets there.
pub(crate) fn next_tls_fragment(prev: bool, node: &ProxyNode) -> bool {
    if node.protocol.supports_tls_fragment() {
        prev || node.tls_fragment
    } else {
        false
    }
}

/// Returns `(split_before_exit, split_after_exit)` for `route`: whether a
/// preceding plaintext hop requested ClientHello segmentation before an `Https`
/// exit's TLS handshake, and whether the final application stream leaving the
/// exit should be wrapped in `TlsFragmentIo`.
pub fn exit_tls_fragment_flags(route: &UpstreamRoute) -> (bool, bool) {
    let before_exit = route.via.iter().fold(false, next_tls_fragment);
    let after_exit = next_tls_fragment(before_exit, &route.exit);
    (before_exit && route.exit.protocol.uses_tls(), after_exit)
}

/// Whether `route` applies initial TLS ClientHello segmentation on any hop or
/// on the final application stream.
pub fn route_uses_tls_fragment(route: &UpstreamRoute) -> bool {
    let mut prev = false;
    for node in route.via.iter().chain(std::iter::once(&route.exit)) {
        if prev && node.protocol.uses_tls() {
            return true;
        }
        prev = next_tls_fragment(prev, node);
    }
    prev
}

/// Wrap `stream` so its first outgoing TLS ClientHello is split across two
/// TCP writes. Enables `TCP_NODELAY` when backed by a raw TCP socket.
pub fn wrap_tls_fragment(mut stream: UpstreamStream) -> UpstreamStream {
    if let Some(tcp) = stream.tcp_mut() {
        let _ = tcp.set_nodelay(true);
    }
    let (io, local, peer) = stream.into_parts();
    UpstreamStream::from_parts(
        Box::new(crate::upstream::tls_fragment::TlsFragmentIo::new(io)),
        local,
        peer,
    )
}

/// Complete a whole route: every front hop, then the exit's tunnel to
/// `host:port`.
pub async fn connect_route(
    stream: UpstreamStream,
    route: &UpstreamRoute,
    host: &str,
    port: u16,
) -> Result<UpstreamStream> {
    let stream = reach_exit(stream, route).await?;
    let (split_before, split_after) = exit_tls_fragment_flags(route);
    let stream =
        tunnel_with_tls_fragment(stream, &route.exit, bare_host(host), port, split_before).await?;
    if split_after {
        Ok(wrap_tls_fragment(stream))
    } else {
        Ok(stream)
    }
}

/// Ask the proxy `via`, already connected on `stream`, to open a TCP tunnel to
/// `host:port`, within [`HOP_TIMEOUT`]. `host` is a bare name or IP literal.
/// HTTPS proxies are wrapped in TLS first; Shadowsocks servers get the
/// target address inside their AEAD stream.
pub async fn tunnel(
    stream: UpstreamStream,
    via: &ProxyNode,
    host: &str,
    port: u16,
) -> Result<UpstreamStream> {
    tunnel_with_tls_fragment(stream, via, host, port, false).await
}

/// Like [`tunnel`], but when `split_before_tls` is `true` and `via` uses TLS
/// (`Https`), splits that hop's own outgoing TLS ClientHello across two TCP
/// writes before running `tls::connect`.
pub async fn tunnel_with_tls_fragment(
    stream: UpstreamStream,
    via: &ProxyNode,
    host: &str,
    port: u16,
    split_before_tls: bool,
) -> Result<UpstreamStream> {
    tokio::time::timeout(HOP_TIMEOUT, hop(stream, via, host, port, split_before_tls))
        .await
        .context("proxy chain hop timed out")?
}

async fn hop(
    stream: UpstreamStream,
    via: &ProxyNode,
    host: &str,
    port: u16,
    split_before_tls: bool,
) -> Result<UpstreamStream> {
    // Without TLS or a cipher the socket stays a plain socket: its halves
    // need no lock, and Linux can splice it.
    let mut stream = stream;
    if !via.protocol.uses_tls() && via.protocol != ProxyProtocol::Shadowsocks {
        if let Some(tcp) = stream.tcp_mut() {
            greet(tcp, via, host, port).await?;
            return Ok(stream);
        }
    }
    if split_before_tls && via.protocol.uses_tls() {
        if let Some(tcp) = stream.tcp_mut() {
            let _ = tcp.set_nodelay(true);
        }
    }
    let (mut io, local, peer) = stream.into_parts();
    if via.protocol.uses_tls() {
        if split_before_tls {
            io = Box::new(crate::upstream::tls_fragment::TlsFragmentIo::new(io));
        }
        io = tls::connect(io, bare_host(&via.host), via.tls_skip_verify).await?;
    }
    if via.protocol == ProxyProtocol::Shadowsocks {
        let (Some(cipher), Some(password)) = (via.cipher, via.password.as_deref()) else {
            bail!("Shadowsocks node needs a cipher and password");
        };
        io = shadowsocks::connect(io, cipher, password, host, port).await?;
    } else {
        greet(&mut io, via, host, port).await?;
    }
    Ok(UpstreamStream::from_parts(io, local, peer))
}

/// Ask a proxy that adds no layer of its own for `host:port`.
async fn greet<S>(io: &mut S, via: &ProxyNode, host: &str, port: u16) -> Result<()>
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
    match via.protocol {
        ProxyProtocol::Http | ProxyProtocol::Https => {
            http::connect(io, Credentials::of(via), host, port).await?;
        }
        ProxyProtocol::Socks5 => {
            socks5::request(io, Credentials::of(via), socks5::CONNECT, host, port).await?;
        }
        ProxyProtocol::Socks4a => {
            socks4::connect(io, via.username.as_deref().unwrap_or(""), host, port).await?;
        }
        ProxyProtocol::Shadowsocks => bail!("Shadowsocks has its own framing"),
        ProxyProtocol::L2tp | ProxyProtocol::Pptp => {
            bail!("a VPN node is reached through its own link")
        }
    }
    Ok(())
}
