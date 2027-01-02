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

fn valid_host(host: &str) -> bool {
    !host.is_empty()
        && host.len() <= 255
        && !host.contains('%')
        && !host.chars().any(|c| c.is_control() || c.is_whitespace())
}

pub(super) fn valid_address(addr: &SocketAddr) -> bool {
    let ip = addr.ip().to_canonical();
    addr.port() != 0
        && !ip.is_unspecified()
        && !ip.is_multicast()
        && !matches!(ip, IpAddr::V4(v4) if v4.octets()[0] == 0 || v4.is_broadcast())
}

fn valid_destination(ep: &Endpoint) -> bool {
    match ep {
        Endpoint::None => false,
        Endpoint::Addr(addr) => valid_address(addr),
        Endpoint::Host(host, port) => {
            let bare = host
                .strip_prefix('[')
                .and_then(|h| h.strip_suffix(']'))
                .unwrap_or(host);
            *port != 0
                && valid_host(host)
                && bare
                    .parse()
                    .map_or(true, |ip| valid_address(&SocketAddr::new(ip, *port)))
        }
    }
}

fn put_endpoint(out: &mut Vec<u8>, ep: &Endpoint) -> io::Result<()> {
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
            if !valid_host(host) {
                return Err(bad("无效的桥接主机名"));
            }
            let host = host.as_bytes();
            out.push(3);
            out.push(host.len() as u8);
            out.extend_from_slice(host);
            out.extend_from_slice(&port.to_be_bytes());
        }
    }
    Ok(())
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
            if !valid_host(&host) {
                return Err(bad("无效的桥接主机名"));
            }
            return Ok(Endpoint::Host(host, r.read_u16().await?));
        }
        _ => return Err(bad("未知的地址类型")),
    };
    Ok(Endpoint::Addr(SocketAddr::new(ip, r.read_u16().await?)))
}

impl Header {
    /// The extension writes this side; here only the tests use it.
    #[cfg(test)]
    pub(crate) fn encode(&self) -> io::Result<Vec<u8>> {
        let mut out = Vec::with_capacity(64 + self.path.len());
        out.extend_from_slice(MAGIC);
        out.push(VERSION);
        out.extend_from_slice(&self.token);
        out.push(self.kind);
        out.extend_from_slice(&self.pid.to_be_bytes());
        if self.path.len() > MAX_PATH {
            return Err(bad("程序路径过长"));
        }
        let path = self.path.as_bytes();
        out.extend_from_slice(&(path.len() as u16).to_be_bytes());
        out.extend_from_slice(path);
        put_endpoint(&mut out, &self.src)?;
        put_endpoint(&mut out, &self.dst)?;
        Ok(out)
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
        let src = read_endpoint(r).await?;
        let dst = read_endpoint(r).await?;
        if !matches!(kind, KIND_TCP | KIND_UDP) || (kind == KIND_TCP && !valid_destination(&dst)) {
            return Err(bad("无效的桥接协议或目标"));
        }
        Ok(Self {
            token,
            kind,
            pid,
            path: String::from_utf8(path).map_err(|_| bad("程序路径不是 UTF-8"))?,
            src,
            dst,
        })
    }
}

/// One UDP datagram frame: the endpoint, then the length-prefixed payload.
pub(crate) fn frame(ep: &Endpoint, payload: &[u8]) -> io::Result<Vec<u8>> {
    let len = u16::try_from(payload.len()).map_err(|_| bad("桥接报文过长"))?;
    if !valid_destination(ep) {
        return Err(bad("无效的桥接目标"));
    }
    let mut out = Vec::with_capacity(payload.len() + 24);
    put_endpoint(&mut out, ep)?;
    out.extend_from_slice(&len.to_be_bytes());
    out.extend_from_slice(payload);
    Ok(out)
}

pub(crate) enum Frame {
    Datagram(Endpoint, Vec<u8>),
    /// A frame with valid wire framing whose destination failed policy checks
    /// (for example multicast, broadcast, unspecified, or port 0). Its payload
    /// has already been consumed so subsequent frames stay aligned.
    InvalidDestination(Endpoint),
}

pub(crate) async fn read_frame_aligned(r: &mut (impl AsyncRead + Unpin)) -> io::Result<Frame> {
    let ep = read_endpoint(r).await?;
    let mut payload = vec![0u8; usize::from(r.read_u16().await?)];
    r.read_exact(&mut payload).await?;
    if !valid_destination(&ep) {
        return Ok(Frame::InvalidDestination(ep));
    }
    Ok(Frame::Datagram(ep, payload))
}

#[cfg(test)]
pub(crate) async fn read_frame(
    r: &mut (impl AsyncRead + Unpin),
) -> io::Result<(Endpoint, Vec<u8>)> {
    match read_frame_aligned(r).await? {
        Frame::Datagram(ep, payload) => Ok((ep, payload)),
        Frame::InvalidDestination(_) => Err(bad("无效的桥接目标")),
    }
}

/// Compare tokens without leaking where they first differ.
pub(crate) fn token_matches(a: &[u8; TOKEN_LEN], b: &[u8; TOKEN_LEN]) -> bool {
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn malformed_addresses_and_oversize_payloads_are_rejected_before_relay() {
        for mut bytes in [&[3, 0, 0, 80][..], &[3, 1, 0, 0, 80], &[3, 1, 0xff, 0, 80]] {
            assert!(read_endpoint(&mut bytes).await.is_err());
        }
        for mut bytes in [&[0, 0, 0][..], &[4, 127, 0, 0, 1, 0, 0, 0, 0]] {
            assert!(read_frame(&mut bytes).await.is_err());
        }
        let endpoint = Endpoint::Addr("[::1]:53".parse().unwrap());
        assert!(frame(&endpoint, &vec![0; 65536]).is_err());
        assert!(frame(&Endpoint::Host("a".repeat(256), 80), b"test").is_err());
    }

    #[tokio::test]
    async fn swift_fixture_matches_the_bridge_and_rejects_invalid_destinations() {
        let peer = Endpoint::Addr("127.0.0.1:443".parse().unwrap());
        let expected = [4, 127, 0, 0, 1, 1, 187, 0, 2, 97, 98];
        assert_eq!(frame(&peer, b"ab").unwrap(), expected);
        let mut bytes = b"PFNE\x01".to_vec();
        bytes.extend([7; TOKEN_LEN]);
        bytes.extend([
            1, 0, 0, 0, 42, 0, 3, 97, 112, 112, 0, 4, 127, 0, 0, 1, 1, 187,
        ]);
        let header = Header::read(&mut bytes.as_slice()).await.unwrap();
        assert_eq!(
            (header.pid, header.path.as_str(), header.dst),
            (42, "app", peer)
        );
        for host in [
            "0.0.0.0",
            "0.1.2.3",
            "::ffff:0.1.2.3",
            "[::ffff:0.1.2.3]",
            "::",
            "::ffff:224.0.0.1",
            "255.255.255.255",
            "fe80::1%en0",
            "bad%host",
        ] {
            assert!(
                frame(&Endpoint::Host(host.into(), 443), b"ab").is_err(),
                "{host}"
            );
        }
        for addr in ["0.0.0.0:443", "0.1.2.3:443", "[::ffff:0.1.2.3]:443"] {
            let parsed: SocketAddr = addr.parse().unwrap();
            assert!(!valid_address(&parsed), "{addr}");
            assert!(frame(&Endpoint::Addr(parsed), b"ab").is_err(), "{addr}");
        }
        let mut pct_host = [3, 3, b'a', b'%', b'b', 0, 80].as_slice();
        assert!(read_endpoint(&mut pct_host).await.is_err());
    }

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
        let bytes = header.encode().unwrap();
        assert_eq!(Header::read(&mut bytes.as_slice()).await.unwrap(), header);
        let six = Endpoint::Addr("[2001:db8::1]:53".parse().unwrap());
        let f = frame(&six, b"hello").unwrap();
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

    #[tokio::test]
    async fn invalid_destination_frame_stays_aligned_for_following_datagrams() {
        // Multicast destination (224.0.0.251:5353) with 4-byte payload, followed by a valid frame.
        let mut stream = vec![4, 224, 0, 0, 251, 0x14, 0xe9, 0, 4, b'm', b'd', b'n', b's'];
        let good_ep = Endpoint::Addr("1.1.1.1:53".parse().unwrap());
        stream.extend(frame(&good_ep, b"dns").unwrap());

        let mut slice = stream.as_slice();
        match read_frame_aligned(&mut slice).await.unwrap() {
            Frame::InvalidDestination(ep) => {
                assert_eq!(ep, Endpoint::Addr("224.0.0.251:5353".parse().unwrap()));
            }
            Frame::Datagram(..) => panic!("expected multicast frame to be flagged invalid"),
        }
        match read_frame_aligned(&mut slice).await.unwrap() {
            Frame::Datagram(ep, payload) => {
                assert_eq!(ep, good_ep);
                assert_eq!(payload, b"dns");
            }
            Frame::InvalidDestination(_) => panic!("expected following valid frame"),
        }
        assert!(slice.is_empty());
    }
}
