//! Loopback UDP/TCP listeners and the TCP-in-channel bridge used by TUN.

use super::service::{DnsService, LocalDecision};
use super::wire;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, UdpSocket};
use tokio::sync::{mpsc, Semaphore};

const MAX_UDP_IN_FLIGHT: usize = 256;
const MAX_TCP_CONNECTIONS: usize = 64;
const TCP_IDLE: Duration = Duration::from_secs(10);
/// Hard cap on buffered unread/unframed RFC 1035 TCP bytes per connection.
const MAX_TCP_FRAMER_BYTES: usize = 128 * 1024;

/// Reassembles RFC 1035 §4.2.2 length-prefixed messages.
#[derive(Default)]
pub(crate) struct TcpFramer {
    buf: Vec<u8>,
}

impl TcpFramer {
    /// Append `chunk` and drain up to 32 complete frames. `Err` means a
    /// zero-length frame or buffer overflow; the connection should close.
    pub(crate) fn push(&mut self, chunk: &[u8]) -> Result<Vec<Vec<u8>>, ()> {
        if self.buf.len().saturating_add(chunk.len()) > MAX_TCP_FRAMER_BYTES {
            return Err(());
        }
        self.buf.extend_from_slice(chunk);
        self.drain()
    }

    /// Drain up to 32 complete frames already sitting in `self.buf`.
    pub(crate) fn drain(&mut self) -> Result<Vec<Vec<u8>>, ()> {
        let mut out = Vec::new();
        loop {
            if self.buf.len() < 2 {
                break;
            }
            let len = usize::from(u16::from_be_bytes([self.buf[0], self.buf[1]]));
            if len == 0 {
                return Err(());
            }
            if self.buf.len() < 2 + len {
                break;
            }
            out.push(self.buf[2..2 + len].to_vec());
            self.buf.drain(..2 + len);
            if out.len() >= 32 {
                break;
            }
        }
        Ok(out)
    }
}

pub(crate) fn frame(message: &[u8]) -> Option<Vec<u8>> {
    let len = u16::try_from(message.len()).ok()?;
    let mut out = len.to_be_bytes().to_vec();
    out.extend_from_slice(message);
    Some(out)
}

async fn send_udp_reply(socket: &UdpSocket, reply: &[u8], peer: SocketAddr) {
    if let Err(err) = socket.send_to(reply, peer).await {
        if err.kind() == std::io::ErrorKind::ConnectionReset {
            let _ = socket.send_to(reply, peer).await;
        }
    }
}

pub(super) async fn serve_udp(socket: Arc<UdpSocket>, service: Arc<DnsService>) {
    crate::udp_socket::configure_udp_socket(&socket);
    let slots = Arc::new(Semaphore::new(MAX_UDP_IN_FLIGHT));
    let mut buf = vec![0u8; 4096];
    loop {
        let (n, peer) = match socket.recv_from(&mut buf).await {
            Ok(pair) => pair,
            Err(err) if crate::udp_socket::is_transient_udp_error(&err) => continue,
            Err(_) => {
                // Non-transient listener errors back off briefly instead of spinning.
                tokio::time::sleep(Duration::from_millis(20)).await;
                continue;
            }
        };
        match service.handle_local(&buf[..n]) {
            LocalDecision::Answered(Some(reply)) => {
                if let Err(err) = socket.try_send_to(&reply, peer) {
                    if err.kind() == std::io::ErrorKind::WouldBlock {
                        if let Ok(permit) = Arc::clone(&slots).try_acquire_owned() {
                            let socket = Arc::clone(&socket);
                            tokio::spawn(async move {
                                send_udp_reply(&socket, &reply, peer).await;
                                drop(permit);
                            });
                        }
                    }
                }
            }
            LocalDecision::Answered(None) => {}
            LocalDecision::Forward(query) => {
                let Ok(permit) = Arc::clone(&slots).try_acquire_owned() else {
                    continue;
                };
                let (data, socket, service) =
                    (buf[..n].to_vec(), Arc::clone(&socket), Arc::clone(&service));
                tokio::spawn(async move {
                    let reply = wire::fit_udp(&data, service.forward(&data, &query).await);
                    send_udp_reply(&socket, &reply, peer).await;
                    drop(permit);
                });
            }
        }
    }
}

pub(crate) async fn serve_stream(mut stream: tokio::net::TcpStream, service: Arc<DnsService>) {
    let mut framer = TcpFramer::default();
    let mut buf = vec![0u8; 4096];
    'conn: loop {
        let n = match tokio::time::timeout(TCP_IDLE, stream.read(&mut buf)).await {
            Ok(Ok(n)) if n > 0 => n,
            _ => break,
        };
        let Ok(mut messages) = framer.push(&buf[..n]) else {
            break;
        };
        while !messages.is_empty() {
            for message in messages {
                let Some(reply) = service.handle(&message).await else {
                    break 'conn;
                };
                let Some(framed) = frame(&reply) else {
                    break 'conn;
                };
                match tokio::time::timeout(TCP_IDLE, stream.write_all(&framed)).await {
                    Ok(Ok(())) => {}
                    _ => break 'conn,
                }
            }
            let Ok(more) = framer.drain() else {
                break 'conn;
            };
            messages = more;
        }
    }
}

pub(super) async fn serve_tcp(listener: TcpListener, service: Arc<DnsService>) {
    let slots = Arc::new(Semaphore::new(MAX_TCP_CONNECTIONS));
    loop {
        let Ok((stream, _)) = listener.accept().await else {
            tokio::time::sleep(Duration::from_millis(20)).await;
            continue;
        };
        let Ok(permit) = Arc::clone(&slots).try_acquire_owned() else {
            continue;
        };
        let service = Arc::clone(&service);
        tokio::spawn(async move {
            serve_stream(stream, service).await;
            drop(permit);
        });
    }
}

/// Serve a TCP DNS conversation carried over the TUN stack's byte channels.
/// Returning drops `to_client`, which closes the guest connection.
pub(crate) async fn serve_bridge(
    service: Arc<DnsService>,
    mut from_client: mpsc::Receiver<Vec<u8>>,
    to_client: mpsc::Sender<Vec<u8>>,
) {
    let mut framer = TcpFramer::default();
    while let Ok(Some(chunk)) = tokio::time::timeout(TCP_IDLE, from_client.recv()).await {
        let Ok(mut messages) = framer.push(&chunk) else {
            return;
        };
        while !messages.is_empty() {
            for message in messages {
                let Some(reply) = service.handle(&message).await else {
                    return;
                };
                let Some(framed) = frame(&reply) else {
                    return;
                };
                match tokio::time::timeout(TCP_IDLE, to_client.send(framed)).await {
                    Ok(Ok(())) => {}
                    _ => return,
                }
            }
            let Ok(more) = framer.drain() else {
                return;
            };
            messages = more;
        }
    }
}

/// Serve one captured UDP flow: every datagram is answered locally and the
/// reply is wrapped by wrap into whatever the caller's return path expects.
/// `sent` runs after each reply is queued.
pub(crate) async fn serve_datagrams(
    service: Arc<DnsService>,
    mut from_client: mpsc::Receiver<Vec<u8>>,
    idle: Duration,
    to_client: mpsc::Sender<Vec<u8>>,
    wrap: impl Fn(&[u8]) -> Option<Vec<u8>>,
    sent: impl Fn(),
) {
    while let Ok(Some(data)) = tokio::time::timeout(idle, from_client.recv()).await {
        let Some(reply) = service.handle(&data).await else {
            continue;
        };
        if let Some(packet) = wrap(&wire::fit_udp(&data, reply)) {
            if to_client.send(packet).await.is_err() {
                return;
            }
            sent();
        }
    }
}

pub(super) fn bind_pair(
    requested: SocketAddr,
) -> anyhow::Result<(std::net::UdpSocket, std::net::TcpListener)> {
    use anyhow::Context;
    let mut last = None;
    let mut held = Vec::new();
    // Port 0 on Windows can pick ports inside Hyper-V/WinNAT exclusion blocks,
    // which return PermissionDenied (10013) rather than AddrInUse. Bind TCP
    // first (respecting TCP exclusions) and hold rejected listeners while
    // retrying so we advance past any 100-port UDP exclusion range.
    let attempts = if requested.port() == 0 { 128 } else { 1 };
    for _ in 0..attempts {
        let tcp = std::net::TcpListener::bind(requested)
            .with_context(|| format!("内置 DNS 无法绑定 TCP {requested}"))?;
        let bound = tcp.local_addr()?;
        match std::net::UdpSocket::bind(bound) {
            Ok(udp) => {
                crate::udp_socket::configure_std_udp_socket(&udp);
                udp.set_nonblocking(true)?;
                tcp.set_nonblocking(true)?;
                return Ok((udp, tcp));
            }
            Err(err) if requested.port() == 0 => {
                last = Some(err);
                held.push(tcp);
            }
            Err(err) => {
                return Err(err).with_context(|| format!("内置 DNS 无法绑定 UDP {requested}"))
            }
        }
    }
    Err(last.map_or_else(
        || anyhow::anyhow!("内置 DNS 无法绑定端口"),
        anyhow::Error::from,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn framer_reassembles_split_and_coalesced_messages() {
        let mut f = TcpFramer::default();
        let a = frame(&[1, 2, 3]).unwrap();
        let b = frame(&[9; 5]).unwrap();
        let joined: Vec<u8> = a.iter().chain(&b).copied().collect();
        assert!(f.push(&joined[..1]).unwrap().is_empty());
        assert!(f.push(&joined[1..4]).unwrap().is_empty());
        let out = f.push(&joined[4..]).unwrap();
        assert_eq!(out, vec![vec![1, 2, 3], vec![9; 5]]);
        assert_eq!(f.push(&[0, 0]), Err(()));
    }

    #[test]
    fn frame_rejects_oversized() {
        assert!(frame(&vec![0; 70_000]).is_none());
    }

    #[test]
    fn framer_drains_past_32_and_caps_buffer_size() {
        let mut f = TcpFramer::default();
        let mut chunk = Vec::new();
        for i in 0..35u8 {
            chunk.extend_from_slice(&frame(&[i, i + 1]).unwrap());
        }
        let first = f.push(&chunk).unwrap();
        assert_eq!(first.len(), 32);
        let rest = f.drain().unwrap();
        assert_eq!(rest.len(), 3);
        assert_eq!(rest[2], vec![34, 35]);

        let mut capped = TcpFramer::default();
        assert_eq!(capped.push(&vec![1; MAX_TCP_FRAMER_BYTES + 1]), Err(()));
    }

    #[test]
    fn bind_pair_configures_udp_socket() {
        let (udp, _tcp) = bind_pair("127.0.0.1:0".parse().unwrap()).unwrap();
        #[cfg(windows)]
        {
            let sock_ref = socket2::SockRef::from(&udp);
            assert!(sock_ref.recv_buffer_size().unwrap() >= 512 * 1024);
            assert!(sock_ref.send_buffer_size().unwrap() >= 512 * 1024);
        }
        #[cfg(not(windows))]
        let _ = udp;
    }
}
