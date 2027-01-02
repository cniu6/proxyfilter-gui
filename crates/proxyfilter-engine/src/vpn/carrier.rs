//! What a link's datagrams travel over: for L2TP a UDP socket, or ESP in UDP
//! once IKE has agreed on keys; for PPTP, PPP frames in GRE.

use super::ipsec::{self, EspSa, IkeSa};
use super::pptp::Pptp;
use anyhow::Result;
use std::io;
use std::net::SocketAddr;
use std::time::{Duration, Instant};
use tokio::net::UdpSocket;

/// A NAT forgets a quiet mapping; one byte keeps it (RFC 3948 §2.3).
const KEEPALIVE: Duration = Duration::from_secs(20);

pub(crate) enum Carrier {
    Udp(Udp),
    /// Its datagrams are the PPP frames themselves.
    Pptp(Box<Pptp>),
}

impl Carrier {
    pub(crate) fn udp(socket: UdpSocket, server: SocketAddr) -> Self {
        Self::Udp(Udp::plain(socket, server))
    }

    pub(crate) async fn ipsec(socket: UdpSocket, server: SocketAddr, psk: &str) -> Result<Self> {
        Udp::ipsec(socket, server, psk).await.map(Self::Udp)
    }

    pub(crate) async fn send(&mut self, datagram: &[u8]) -> io::Result<()> {
        match self {
            Self::Udp(udp) => udp.send(datagram).await,
            Self::Pptp(pptp) => pptp.send(datagram).await,
        }
    }

    pub(crate) async fn keepalive(&mut self) {
        match self {
            Self::Udp(udp) => udp.keepalive().await,
            Self::Pptp(pptp) => pptp.keepalive().await,
        }
    }

    /// Tell the server this end is done.
    pub(crate) async fn close(&mut self) {
        match self {
            Self::Udp(udp) => udp.close().await,
            Self::Pptp(pptp) => pptp.close().await,
        }
    }

    /// The tunnel has answered: the server's port is settled from here on.
    pub(crate) fn settle_peer(&mut self) {
        if let Self::Udp(udp) = self {
            udp.settled = true;
        }
    }

    pub(crate) async fn recv(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self {
            Self::Udp(udp) => udp.recv(buf).await,
            Self::Pptp(pptp) => pptp.recv(buf).await,
        }
    }

    /// A datagram already waiting, if any.
    pub(crate) fn try_recv(&mut self, buf: &mut [u8]) -> Option<io::Result<usize>> {
        match self {
            Self::Udp(udp) => udp.try_recv(buf),
            Self::Pptp(pptp) => pptp.try_recv(buf),
        }
    }
}

pub(crate) struct Udp {
    socket: UdpSocket,
    /// A server may answer from another port than the one it was asked on.
    server: SocketAddr,
    settled: bool,
    ipsec: Option<Box<Ipsec>>,
}

struct Ipsec {
    ike: IkeSa,
    esp: EspSa,
    sent: Instant,
}

enum Taken {
    Datagram(usize),
    Nothing,
    /// The server ended the IPsec connection.
    Ended,
}

impl Udp {
    fn plain(socket: UdpSocket, server: SocketAddr) -> Self {
        Self {
            socket,
            server,
            settled: false,
            ipsec: None,
        }
    }

    /// Negotiate IPsec with the pre-shared key, then carry the datagrams for
    /// `server` (its L2TP address and port) inside it.
    async fn ipsec(socket: UdpSocket, server: SocketAddr, psk: &str) -> Result<Self> {
        let ike = SocketAddr::new(server.ip(), ipsec::IKE_PORT);
        let agreed = ipsec::establish(&socket, ike, server.port(), psk).await?;
        Ok(Self {
            socket,
            server: agreed.server,
            settled: true,
            ipsec: Some(Box::new(Ipsec {
                ike: agreed.ike,
                esp: agreed.esp,
                sent: Instant::now(),
            })),
        })
    }

    async fn send(&mut self, datagram: &[u8]) -> io::Result<()> {
        let Some(ipsec) = &mut self.ipsec else {
            return self.socket.send_to(datagram, self.server).await.map(drop);
        };
        let packet = ipsec.esp.seal(datagram).map_err(io::Error::other)?;
        ipsec.sent = Instant::now();
        self.socket.send_to(&packet, self.server).await.map(drop)
    }

    async fn keepalive(&mut self) {
        if let Some(ipsec) = &mut self.ipsec {
            if ipsec.sent.elapsed() >= KEEPALIVE {
                ipsec.sent = Instant::now();
                let _ = self.socket.send_to(&[0xff], self.server).await;
            }
        }
    }

    /// Tell the server the IPsec connection is over.
    async fn close(&mut self) {
        if let Some(ipsec) = &mut self.ipsec {
            for packet in ipsec.ike.goodbyes(ipsec.esp.inbound.spi) {
                let _ = self.socket.send_to(&packet, self.server).await;
            }
        }
    }

    /// What `buf[..n]` from `from` holds for the tunnel, left at its start.
    fn take(&mut self, buf: &mut [u8], n: usize, from: SocketAddr) -> Taken {
        if from.ip().to_canonical() != self.server.ip().to_canonical() {
            return Taken::Nothing;
        }
        let Some(ipsec) = &mut self.ipsec else {
            if !self.settled {
                self.server = from;
            } else if from.port() != self.server.port() {
                return Taken::Nothing;
            }
            return Taken::Datagram(n);
        };
        if n < 4 {
            return Taken::Nothing;
        }
        if buf[..4] == ipsec::MARKER[..] {
            return if ipsec.ike.is_goodbye(&buf[4..n]) {
                Taken::Ended
            } else {
                Taken::Nothing
            };
        }
        match ipsec.esp.open(&buf[..n]) {
            Some(datagram) if datagram.len() <= buf.len() => {
                buf[..datagram.len()].copy_from_slice(&datagram);
                Taken::Datagram(datagram.len())
            }
            _ => Taken::Nothing,
        }
    }

    async fn recv(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        loop {
            let (n, from) = self.socket.recv_from(buf).await?;
            match self.take(buf, n, from) {
                Taken::Datagram(n) => return Ok(n),
                Taken::Nothing => {}
                Taken::Ended => return Err(ended()),
            }
        }
    }

    fn try_recv(&mut self, buf: &mut [u8]) -> Option<io::Result<usize>> {
        loop {
            match self.socket.try_recv_from(buf) {
                Ok((n, from)) => match self.take(buf, n, from) {
                    Taken::Datagram(n) => return Some(Ok(n)),
                    Taken::Nothing => {}
                    Taken::Ended => return Some(Err(ended())),
                },
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => return None,
                Err(error) => return Some(Err(error)),
            }
        }
    }
}

fn ended() -> io::Error {
    io::Error::new(
        io::ErrorKind::ConnectionAborted,
        "VPN 服务器结束了 IPsec 连接",
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn the_port_follows_the_server_only_until_it_has_answered() {
        let bind = || UdpSocket::bind("127.0.0.1:0");
        let client = bind().await.unwrap();
        let to = client.local_addr().unwrap();
        let (asked, answering, other) = (
            bind().await.unwrap(),
            bind().await.unwrap(),
            bind().await.unwrap(),
        );
        let mut carrier = Carrier::udp(client, asked.local_addr().unwrap());
        let mut buf = [0; 16];
        answering.send_to(b"reply", to).await.unwrap();
        assert_eq!(carrier.recv(&mut buf).await.unwrap(), 5);
        carrier.settle_peer();
        other.send_to(b"stray", to).await.unwrap();
        answering.send_to(b"again!", to).await.unwrap();
        assert_eq!(carrier.recv(&mut buf).await.unwrap(), 6);
        carrier.send(b"x").await.unwrap();
        assert_eq!(answering.recv(&mut buf).await.unwrap(), 1);
    }
}
