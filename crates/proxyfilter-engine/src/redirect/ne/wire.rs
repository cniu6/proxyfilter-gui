//! The loopback protocol between the ProxyFilter system extension and this
//! process. Every app flow the extension takes over becomes one TCP
//! connection to our bridge port, opened with a [`Header`]. All integers are
//! big-endian. The Swift side is `macos/NetworkExtension/Extension/Wire.swift`.
//!
//! ```text
//! header   = "PFNE" version:u8=1 token:[32] kind:u8(1 tcp, 2 udp)
//!            pid:u32 path_len:u16 path:utf8 src:endpoint dst:endpoint
//! endpoint = 0                          (none)
//!          | 4 ip:[4]  port:u16
//!          | 6 ip:[16] port:u16
//!          | 3 len:u8 host:utf8 port:u16 (the app connected by name)
//! tcp      : after the header, the app's byte stream in both directions
//! udp      : app → us  dst:endpoint len:u16 payload
//!            us → app  src:endpoint len:u16 payload
//! ```

use std::io;
use std::net::{IpAddr, SocketAddr};
use tokio::io::{AsyncRead, AsyncReadExt};

pub(crate) const MAGIC: &[u8; 4] = b"PFNE";
pub(crate) const VERSION: u8 = 1;
pub(crate) const TOKEN_LEN: usize = 32;
pub(crate) const KIND_TCP: u8 = 1;
pub(crate) const KIND_UDP: u8 = 2;
const MAX_PATH: usize = 4096;

/// Where a flow or datagram is going, as the app named it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Endpoint {
    None,
    Addr(SocketAddr),
    Host(String, u16),
}

/// The first bytes of every bridge connection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Header {
    pub token: [u8; TOKEN_LEN],
    pub kind: u8,
    pub pid: u32,
    pub path: String,
    pub src: Endpoint,
    pub dst: Endpoint,
}

fn bad(msg: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg.to_owned())
}

pub(crate) fn put_endpoint(out: &mut Vec<u8>, ep: &Endpoint) {
    match ep {
        Endpoint::None => out.push(0),
        Endpoint::Addr(SocketAddr::V4(a)) => {
            out.push(4);
            out.extend_from_slice(&a.ip().octets());
            out.extend_from_slice(&a.port().to_be_bytes());
        }
        Endpoint::Addr(SocketAddr::V6(a)) => {
            out.push(6);
            out.extend_from_slice(&a.ip().octets());
            out.extend_from_slice(&a.port().to_be_bytes());
        }
        Endpoint::Host(host, port) => {
            let host = &host.as_bytes()[..host.len().min(255)];
            out.push(3);
            out.push(host.len() as u8);
            out.extend_from_slice(host);
            out.extend_from_slice(&port.to_be_bytes());
        }
    }
}

pub(crate) async fn read_endpoint(r: &mut (impl AsyncRead + Unpin)) -> io::Result<Endpoint> {
    let ip = match r.read_u8().await? {
        0 => return Ok(Endpoint::None),
        4 => {
            let mut b = [0u8; 4];
            r.read_exact(&mut b).await?;
            IpAddr::from(b)
        }
        6 => {
            let mut b = [0u8; 16];
            r.read_exact(&mut b).await?;
            IpAddr::from(b)
        }
        3 => {
            let mut host = vec![0u8; usize::from(r.read_u8().await?)];
            r.read_exact(&mut host).await?;
            let host = String::from_utf8(host).map_err(|_| bad("主机名不是 UTF-8"))?;
            return Ok(Endpoint::Host(host, r.read_u16().await?));
        }
        _ => return Err(bad("未知的地址类型")),
    };
    Ok(Endpoint::Addr(SocketAddr::new(ip, r.read_u16().await?)))
}

impl Header {
    /// The extension writes this side; here only the tests use it.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(64 + self.path.len());
        out.extend_from_slice(MAGIC);
        out.push(VERSION);
        out.extend_from_slice(&self.token);
        out.push(self.kind);
        out.extend_from_slice(&self.pid.to_be_bytes());
        let path = &self.path.as_bytes()[..self.path.len().min(MAX_PATH)];
        out.extend_from_slice(&(path.len() as u16).to_be_bytes());
        out.extend_from_slice(path);
        put_endpoint(&mut out, &self.src);
        put_endpoint(&mut out, &self.dst);
        out
    }

    pub(crate) async fn read(r: &mut (impl AsyncRead + Unpin)) -> io::Result<Self> {
        let mut magic = [0u8; 5];
        r.read_exact(&mut magic).await?;
        if &magic[..4] != MAGIC || magic[4] != VERSION {
            return Err(bad("不是 ProxyFilter 扩展的连接"));
        }
        let mut token = [0u8; TOKEN_LEN];
        r.read_exact(&mut token).await?;
        let kind = r.read_u8().await?;
        let pid = r.read_u32().await?;
        let len = usize::from(r.read_u16().await?);
        if len > MAX_PATH {
            return Err(bad("程序路径过长"));
        }
        let mut path = vec![0u8; len];
        r.read_exact(&mut path).await?;
        Ok(Self {
            token,
            kind,
            pid,
            path: String::from_utf8_lossy(&path).into_owned(),
            src: read_endpoint(r).await?,
            dst: read_endpoint(r).await?,
        })
    }
}

/// One UDP datagram frame: the endpoint, then the length-prefixed payload.
pub(crate) fn frame(ep: &Endpoint, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(payload.len() + 24);
    put_endpoint(&mut out, ep);
    out.extend_from_slice(&(payload.len().min(u16::MAX as usize) as u16).to_be_bytes());
    out.extend_from_slice(&payload[..payload.len().min(u16::MAX as usize)]);
    out
}

pub(crate) async fn read_frame(
    r: &mut (impl AsyncRead + Unpin),
) -> io::Result<(Endpoint, Vec<u8>)> {
    let ep = read_endpoint(r).await?;
    let mut payload = vec![0u8; usize::from(r.read_u16().await?)];
    r.read_exact(&mut payload).await?;
    Ok((ep, payload))
}

/// Compare tokens without leaking where they first differ.
pub(crate) fn token_matches(a: &[u8; TOKEN_LEN], b: &[u8; TOKEN_LEN]) -> bool {
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn header_and_frames_round_trip() {
        let header = Header {
            token: [7; TOKEN_LEN],
            kind: KIND_TCP,
            pid: 4242,
            path: "/Applications/Safari.app/Contents/MacOS/Safari".into(),
            src: Endpoint::Addr("192.168.1.2:50000".parse().unwrap()),
            dst: Endpoint::Host("example.com".into(), 443),
        };
        let bytes = header.encode();
        assert_eq!(Header::read(&mut bytes.as_slice()).await.unwrap(), header);
        let six = Endpoint::Addr("[2001:db8::1]:53".parse().unwrap());
        let f = frame(&six, b"hello");
        assert_eq!(
            read_frame(&mut f.as_slice()).await.unwrap(),
            (six, b"hello".to_vec())
        );
        let mut wrong = bytes.clone();
        wrong[4] = 9;
        assert!(Header::read(&mut wrong.as_slice()).await.is_err());
        assert!(token_matches(&[1; 32], &[1; 32]));
        assert!(!token_matches(&[1; 32], &[2; 32]));
    }
}
