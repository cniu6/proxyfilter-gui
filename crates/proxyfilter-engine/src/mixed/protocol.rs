//! Shared target validation and client-side protocol negotiation.
//!
//! One port serves HTTP (plain and CONNECT), SOCKS4, SOCKS4a and SOCKS5, told
//! apart by the first byte, which is what a "mixed" port serves elsewhere. A
//! port can also be limited to one of the two families.

use super::{http, socks};
use anyhow::{bail, ensure, Result};
use proxyfilter_core::{PortAuth, PortProtocol};
use std::net::{IpAddr, SocketAddr};
use tokio::io::{AsyncWriteExt, BufReader};
use tokio::net::TcpStream;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Command {
    HttpConnect,
    HttpPlain,
    SocksConnect,
    Socks4Connect,
    UdpAssociate,
}

pub(super) struct Endpoint {
    pub host: String,
    pub port: u16,
}

impl Endpoint {
    pub(super) fn new(host: &str, port: u16) -> Result<Self> {
        if let Ok(ip) = host.parse::<IpAddr>() {
            return Ok(Self {
                host: ip.to_canonical().to_string(),
                port,
            });
        }
        // A SOCKS domain can later appear verbatim in an HTTP CONNECT authority.
        let dns = host.strip_suffix('.').unwrap_or(host);
        ensure!(
            dns.len() <= 253
                && dns.split('.').all(|label| !label.is_empty()
                    && label.len() <= 63
                    && !label.starts_with('-')
                    && !label.ends_with('-')
                    && label
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')),
            "invalid target host"
        );
        Ok(Self {
            host: host.to_ascii_lowercase(),
            port,
        })
    }
}

pub(super) struct Request {
    pub command: Command,
    pub target: Endpoint,
    pub initial_payload: Vec<u8>,
}

/// Compare secrets without stopping at the first different byte.
pub(super) fn same_secret(given: &[u8], expected: &[u8]) -> bool {
    let mut diff = given.len() ^ expected.len();
    for (i, byte) in expected.iter().enumerate() {
        diff |= usize::from(byte ^ given.get(i).copied().unwrap_or(0));
    }
    diff == 0
}

pub(super) async fn negotiate(
    stream: &mut BufReader<TcpStream>,
    auth: Option<&PortAuth>,
    accepts: PortProtocol,
) -> Result<Request> {
    let mut first = [0];
    ensure!(
        stream.get_ref().peek(&mut first).await? == 1,
        "empty request"
    );
    let socks = matches!(first[0], 4 | 5);
    let allowed = if socks {
        accepts.accepts_socks()
    } else {
        accepts.accepts_http()
    };
    if !allowed {
        refuse(stream.get_mut(), first[0]).await?;
        bail!("this port does not accept that protocol");
    }
    match first[0] {
        5 => return socks::request(stream.get_mut(), auth).await,
        4 => return socks::request_v4(stream.get_mut(), auth).await,
        _ => {}
    }
    let result = http::request(stream, auth).await;
    if let Err(error) = &result {
        let answer: &[u8] = if error.is::<http::Unauthorized>() {
            b"HTTP/1.1 407 Proxy Authentication Required\r\n\
              Proxy-Authenticate: Basic realm=\"ProxyFilter\"\r\n\
              Proxy-Connection: close\r\nConnection: close\r\nContent-Length: 0\r\n\r\n"
        } else {
            b"HTTP/1.1 400 Bad Request\r\nConnection: close\r\n\r\n"
        };
        stream.write_all(answer).await?;
    }
    result
}

/// Say no in the client's own protocol, after taking in what it has sent so
/// that closing does not reset the connection before the answer arrives.
async fn refuse(stream: &mut TcpStream, first: u8) -> Result<()> {
    let mut sent = [0; 512];
    let _ = stream.try_read(&mut sent);
    match first {
        5 => stream.write_all(&[5, 0xff]).await?,
        4 => socks::reply_v4(stream, false).await?,
        _ => {
            stream
                .write_all(b"HTTP/1.1 400 Bad Request\r\nConnection: close\r\n\r\n")
                .await?
        }
    }
    Ok(())
}

pub(super) enum Reply {
    Connected(SocketAddr),
    Denied,
    Unavailable,
    Timeout,
}

impl Command {
    pub(super) async fn reply(self, stream: &mut TcpStream, reply: Reply) -> Result<()> {
        if self == Command::HttpConnect {
            let status = match reply {
                Reply::Connected(_) => "200 Connection Established",
                Reply::Denied => "403 Forbidden",
                Reply::Unavailable => "502 Bad Gateway",
                Reply::Timeout => "504 Gateway Timeout",
            };
            stream
                .write_all(format!("HTTP/1.1 {status}\r\n\r\n").as_bytes())
                .await?;
            return Ok(());
        }
        if self == Command::Socks4Connect {
            return socks::reply_v4(stream, matches!(reply, Reply::Connected(_))).await;
        }
        if self == Command::HttpPlain {
            // Plain HTTP proxy requests forward the origin server's response directly.
            let status = match reply {
                Reply::Connected(_) => return Ok(()),
                Reply::Denied => "403 Forbidden",
                Reply::Unavailable => "502 Bad Gateway",
                Reply::Timeout => "504 Gateway Timeout",
            };
            stream
                .write_all(format!("HTTP/1.1 {status}\r\nConnection: close\r\n\r\n").as_bytes())
                .await?;
            return Ok(());
        }
        let (code, bound) = match reply {
            Reply::Connected(bound) => (0, Some(bound)),
            Reply::Denied => (2, None),
            Reply::Unavailable => (1, None),
            Reply::Timeout => (6, None),
        };
        socks::reply(stream, code, bound).await
    }
}

#[cfg(test)]
mod tests;
