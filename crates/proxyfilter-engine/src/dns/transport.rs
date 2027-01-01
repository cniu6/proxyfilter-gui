//! One question to one resolver, over plain DNS or DNS-over-HTTPS, on a
//! socket of our own or on a stream something else opened (a proxy tunnel).

use super::wire;
use crate::tun::device::OutboundGuard;
use crate::upstream::{tls, Io};
use anyhow::{ensure, Context, Result};
use http_body_util::{BodyExt, Full, Limited};
use hyper::body::Bytes;
use hyper::header::{ACCEPT, CONTENT_TYPE, HOST};
use hyper::{Request, Version};
use hyper_util::rt::{TokioExecutor, TokioIo};
use parking_lot::Mutex;
use proxyfilter_core::{DnsUpstream, DohUrl};
use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpSocket, TcpStream, UdpSocket};

const DNS_MESSAGE: &str = "application/dns-message";
const MAX_MESSAGE: usize = u16::MAX as usize;
/// A kept DoH connection is not trusted after this long without a query.
const KEEP_IDLE: Duration = Duration::from_secs(30);
/// A kept connection that does not answer this fast may be dead (a changed
/// network, an expired NAT entry); a new one is opened instead.
const KEEP_WAIT: Duration = Duration::from_millis(1500);

type Sender = hyper::client::conn::http2::SendRequest<Full<Bytes>>;

/// HTTP/2 connections to DoH servers kept between queries, so that a lookup
/// after the first costs one round trip, not a TCP and TLS handshake as well.
#[derive(Default)]
pub(crate) struct DohPool {
    kept: Mutex<HashMap<String, Kept>>,
    next_id: AtomicU64,
}

struct Kept {
    id: u64,
    sender: Sender,
    /// The connection left through this; another guard needs another one.
    guard: OutboundGuard,
    used: Instant,
}

impl DohPool {
    fn get(&self, key: &str, guard: OutboundGuard) -> Option<(u64, Sender)> {
        let mut kept = self.kept.lock();
        let entry = kept.get_mut(key)?;
        if entry.guard != guard || entry.sender.is_closed() || entry.used.elapsed() >= KEEP_IDLE {
            kept.remove(key);
            return None;
        }
        entry.used = Instant::now();
        Some((entry.id, entry.sender.clone()))
    }

    fn put(&self, key: String, guard: OutboundGuard, sender: Sender) -> u64 {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let used = Instant::now();
        self.kept.lock().insert(
            key,
            Kept {
                id,
                sender,
                guard,
                used,
            },
        );
        id
    }

    fn forget(&self, key: &str, id: u64) {
        let mut kept = self.kept.lock();
        if kept.get(key).is_some_and(|entry| entry.id == id) {
            kept.remove(key);
        }
    }
}

/// Ask `server` from this machine. `guard` keeps the socket out of our own
/// capture. A DoH server written as a name is looked up with `bootstrap`
/// first, or the system resolver when there is none. The caller bounds the
/// time.
pub(crate) async fn direct(
    server: &DnsUpstream,
    packet: &[u8],
    guard: OutboundGuard,
    bootstrap: &[SocketAddr],
) -> Result<Vec<u8>> {
    direct_kept(None, server, packet, guard, bootstrap).await
}

/// [`direct`], reusing and keeping DoH connections in `pool`.
pub(crate) async fn direct_kept(
    pool: Option<&DohPool>,
    server: &DnsUpstream,
    packet: &[u8],
    guard: OutboundGuard,
    bootstrap: &[SocketAddr],
) -> Result<Vec<u8>> {
    let response = match server {
        DnsUpstream::Plain(addr) => {
            let response = udp(*addr, packet, guard).await?;
            if wire::is_truncated(&response) {
                framed(&mut connect(*addr, guard).await?, packet).await?
            } else {
                response
            }
        }
        DnsUpstream::Https(url) => {
            let key = format!("{}{}", url.authority(), url.path);
            if let Some(pool) = pool {
                if let Some((id, mut sender)) = pool.get(&key, guard) {
                    let asked = send_h2(&mut sender, url, packet);
                    match tokio::time::timeout(KEEP_WAIT, asked).await {
                        Ok(Ok(response)) => match checked(response, packet) {
                            Ok(valid) => return Ok(valid),
                            Err(_) => pool.forget(&key, id),
                        },
                        _ => pool.forget(&key, id),
                    }
                }
            }
            let mut last = None;
            let mut stream = None;
            for ip in addresses(url, guard, bootstrap).await?.into_iter().take(4) {
                match connect(SocketAddr::new(ip, url.port), guard).await {
                    Ok(connected) => {
                        stream = Some(connected);
                        break;
                    }
                    Err(err) => last = Some(err),
                }
            }
            let Some(stream) = stream else {
                return Err(last.unwrap_or_else(|| anyhow::anyhow!("无法解析 DoH 服务器地址")));
            };
            match pool {
                Some(pool) => {
                    let (io, h2) = tls::connect_https(Box::new(stream), &url.host).await?;
                    if h2 {
                        let (mut sender, connection) = hyper::client::conn::http2::handshake(
                            TokioExecutor::new(),
                            TokioIo::new(io),
                        )
                        .await?;
                        // Ends when the sender is dropped or the server closes.
                        tokio::spawn(connection);
                        let response = send_h2(&mut sender, url, packet).await?;
                        pool.put(key, guard, sender);
                        response
                    } else {
                        http1(TokioIo::new(io), url, packet).await?
                    }
                }
                None => https(Box::new(stream), url, packet).await?,
            }
        }
    };
    checked(response, packet)
}

/// Ask a DoH server at an address found for its name.
pub(crate) async fn direct_at(
    url: &DohUrl,
    ip: IpAddr,
    packet: &[u8],
    guard: OutboundGuard,
) -> Result<Vec<u8>> {
    let stream = connect(SocketAddr::new(ip, url.port), guard).await?;
    checked(https(Box::new(stream), url, packet).await?, packet)
}

/// Ask `server` over a stream already connected to it (TCP DNS, or TLS and
/// HTTP for DoH).
pub(crate) async fn over_stream(
    mut io: Box<dyn Io>,
    server: &DnsUpstream,
    packet: &[u8],
) -> Result<Vec<u8>> {
    let response = match server {
        DnsUpstream::Plain(_) => framed(&mut io, packet).await?,
        DnsUpstream::Https(url) => https(io, url, packet).await?,
    };
    checked(response, packet)
}

fn checked(response: Vec<u8>, packet: &[u8]) -> Result<Vec<u8>> {
    ensure!(
        wire::response_id(&response) == wire::response_id(packet)
            && wire::is_response(&response)
            && wire::matches_question(&response, packet),
        "上游响应不匹配"
    );
    Ok(response)
}

async fn addresses(
    url: &DohUrl,
    guard: OutboundGuard,
    bootstrap: &[SocketAddr],
) -> Result<Vec<IpAddr>> {
    if let Some(ip) = url.ip() {
        ensure!(super::node::usable(&ip), "DoH 服务器地址无效");
        return Ok(vec![ip]);
    }
    ensure!(!bootstrap.is_empty(), "无法解析 DoH 服务器地址");
    let host = url.host.trim_end_matches('.');
    let mut found = Vec::new();
    for qtype in [wire::TYPE_A, wire::TYPE_AAAA] {
        for &resolver in bootstrap {
            let query = wire::build_query(super::service::next_id(), host, qtype)
                .context("域名无法编码")?;
            let response = match udp(resolver, &query, guard).await {
                Ok(resp) if wire::is_truncated(&resp) => {
                    let Ok(mut stream) = connect(resolver, guard).await else {
                        continue;
                    };
                    let Ok(full) = framed(&mut stream, &query).await else {
                        continue;
                    };
                    let Ok(verified) = checked(full, &query) else {
                        continue;
                    };
                    verified
                }
                Ok(resp) => resp,
                Err(_) => continue,
            };
            if let Ok(parsed) = wire::parse_response_addrs(&response) {
                if parsed.rcode == wire::RCODE_OK {
                    for ip in parsed.addrs.into_iter().filter(super::node::usable) {
                        if !found.contains(&ip) {
                            found.push(ip);
                        }
                    }
                    break;
                }
            }
        }
    }
    ensure!(!found.is_empty(), "无法解析 DoH 服务器地址");
    Ok(found)
}

async fn udp(resolver: SocketAddr, packet: &[u8], guard: OutboundGuard) -> Result<Vec<u8>> {
    let fallback: IpAddr = if resolver.is_ipv4() {
        [0, 0, 0, 0].into()
    } else {
        [0u16; 8].into()
    };
    let socket = if let Some(src) = guard.preferred_bind_ip(resolver) {
        match UdpSocket::bind((src, 0)).await {
            Ok(sock) => sock,
            Err(err) if err.kind() == std::io::ErrorKind::AddrNotAvailable => {
                #[cfg(windows)]
                {
                    crate::tun::windows_egress::invalidate();
                    if let Some(fresh) = guard.preferred_bind_ip(resolver) {
                        match UdpSocket::bind((fresh, 0)).await {
                            Ok(sock) => sock,
                            Err(_) => UdpSocket::bind((fallback, 0)).await?,
                        }
                    } else {
                        UdpSocket::bind((fallback, 0)).await?
                    }
                }
                #[cfg(not(windows))]
                {
                    UdpSocket::bind((fallback, 0)).await?
                }
            }
            Err(err) => return Err(err.into()),
        }
    } else {
        UdpSocket::bind((fallback, 0)).await?
    };
    crate::udp_socket::configure_udp_socket(&socket);
    guard.protect(&socket, resolver)?;
    socket.connect(resolver).await?;
    socket.send(packet).await?;
    let id = wire::response_id(packet);
    let mut buf = vec![0u8; 4096];
    loop {
        let n = match socket.recv(&mut buf).await {
            Ok(n) => n,
            Err(err) if crate::udp_socket::is_transient_udp_error(&err) => continue,
            Err(err) => return Err(err.into()),
        };
        let response = &buf[..n];
        if wire::response_id(response) == id
            && wire::is_response(response)
            && wire::matches_question(response, packet)
        {
            return Ok(response.to_vec());
        }
    }
}

async fn connect(server: SocketAddr, guard: OutboundGuard) -> Result<TcpStream> {
    let socket = if server.is_ipv4() {
        TcpSocket::new_v4()?
    } else {
        TcpSocket::new_v6()?
    };
    guard.protect(&socket, server)?;
    let first = socket.connect(server).await;
    #[cfg(windows)]
    let stream = if matches!(guard, OutboundGuard::WindowsUnicastIf { .. })
        && first
            .as_ref()
            .is_err_and(|e| e.kind() == std::io::ErrorKind::AddrNotAvailable)
    {
        crate::tun::windows_egress::invalidate();
        let retry = if server.is_ipv4() {
            TcpSocket::new_v4()?
        } else {
            TcpSocket::new_v6()?
        };
        guard.protect(&retry, server)?;
        retry.connect(server).await?
    } else {
        first?
    };
    #[cfg(not(windows))]
    let stream = first?;
    let _ = stream.set_nodelay(true);
    Ok(stream)
}

/// RFC 1035 TCP framing: a two-byte length before each message.
async fn framed<S>(stream: &mut S, packet: &[u8]) -> Result<Vec<u8>>
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + ?Sized,
{
    let len = u16::try_from(packet.len()).context("查询过长")?;
    let mut message = len.to_be_bytes().to_vec();
    message.extend_from_slice(packet);
    stream.write_all(&message).await?;
    stream.flush().await?;
    let mut len_buf = [0u8; 2];
    stream.read_exact(&mut len_buf).await?;
    let len = usize::from(u16::from_be_bytes(len_buf));
    ensure!(len > 0, "上游 TCP 响应为空");
    let mut response = vec![0u8; len];
    stream.read_exact(&mut response).await?;
    Ok(response)
}

/// The RFC 8484 POST for `packet`.
fn post(url: &DohUrl, packet: &[u8], h2: bool) -> Result<Request<Full<Bytes>>> {
    let request = Request::post(if h2 {
        format!("https://{}{}", url.authority(), url.path)
    } else {
        url.path.clone()
    })
    .header(CONTENT_TYPE, DNS_MESSAGE)
    .header(ACCEPT, DNS_MESSAGE);
    let request = if h2 {
        request.version(Version::HTTP_2)
    } else {
        request.header(HOST, url.authority())
    };
    Ok(request.body(Full::new(Bytes::copy_from_slice(packet)))?)
}

async fn answer(response: hyper::Response<hyper::body::Incoming>) -> Result<Vec<u8>> {
    ensure!(
        response.status() == 200,
        "DoH 服务器返回 {}",
        response.status()
    );
    let body = Limited::new(response.into_body(), MAX_MESSAGE)
        .collect()
        .await
        .map_err(|_| anyhow::anyhow!("DoH 响应读取失败"))?;
    Ok(body.to_bytes().to_vec())
}

/// One query on a connection that stays open.
async fn send_h2(sender: &mut Sender, url: &DohUrl, packet: &[u8]) -> Result<Vec<u8>> {
    sender.ready().await?;
    answer(sender.send_request(post(url, packet, true)?).await?).await
}

/// RFC 8484 POST over a fresh TLS connection to `url`.
async fn https(io: Box<dyn Io>, url: &DohUrl, packet: &[u8]) -> Result<Vec<u8>> {
    let (io, h2) = tls::connect_https(io, &url.host).await?;
    let io = TokioIo::new(io);
    if !h2 {
        return http1(io, url, packet).await;
    }
    // The connection is driven here, beside the request, so nothing outlives
    // the query or depends on another runtime.
    let (mut sender, connection) =
        hyper::client::conn::http2::handshake(TokioExecutor::new(), io).await?;
    exchange(sender.send_request(post(url, packet, true)?), connection).await
}

async fn http1<T>(io: T, url: &DohUrl, packet: &[u8]) -> Result<Vec<u8>>
where
    T: hyper::rt::Read + hyper::rt::Write + Unpin + 'static,
{
    let (mut sender, connection) = hyper::client::conn::http1::handshake(io).await?;
    exchange(sender.send_request(post(url, packet, false)?), connection).await
}

async fn exchange<E>(
    response: impl std::future::Future<Output = hyper::Result<hyper::Response<hyper::body::Incoming>>>,
    connection: impl std::future::Future<Output = std::result::Result<(), E>>,
) -> Result<Vec<u8>> {
    let read = async { answer(response.await?).await };
    tokio::pin!(read, connection);
    tokio::select! {
        biased;
        result = &mut read => result,
        // A server may close right after answering; what arrived still counts.
        _ = &mut connection => read.await,
    }
}

#[cfg(test)]
#[path = "transport_tests.rs"]
mod tests;
