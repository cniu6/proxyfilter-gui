//! Shared target validation and client-side protocol negotiation.

use super::{http, socks};
use anyhow::{ensure, Result};
use std::net::{IpAddr, SocketAddr};
use tokio::io::{AsyncWriteExt, BufReader};
use tokio::net::TcpStream;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Command {
    HttpConnect,
    HttpPlain,
    SocksConnect,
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

pub(super) async fn negotiate(stream: &mut BufReader<TcpStream>) -> Result<Request> {
    let mut first = [0];
    ensure!(
        stream.get_ref().peek(&mut first).await? == 1,
        "empty request"
    );
    if first[0] == 5 {
        return socks::request(stream.get_mut()).await;
    }
    let result = http::request(stream).await;
    if result.is_err() {
        stream
            .write_all(b"HTTP/1.1 400 Bad Request\r\nConnection: close\r\n\r\n")
            .await?;
    }
    result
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
