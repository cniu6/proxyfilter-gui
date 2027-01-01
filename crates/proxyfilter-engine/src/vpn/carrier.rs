//! What the datagrams of an L2TP tunnel travel over.

use std::io;
use std::net::SocketAddr;
use tokio::net::UdpSocket;

/// A UDP socket to one server.
pub(crate) struct Carrier {
    socket: UdpSocket,
    /// A server may answer from another port than the one it was asked on.
    server: SocketAddr,
}

impl Carrier {
    pub(crate) fn udp(socket: UdpSocket, server: SocketAddr) -> Self {
        Self { socket, server }
    }

    pub(crate) async fn send(&self, datagram: &[u8]) -> io::Result<()> {
        self.socket.send_to(datagram, self.server).await.map(drop)
    }

    fn accept(&mut self, from: SocketAddr) -> bool {
        let same = from.ip().to_canonical() == self.server.ip().to_canonical();
        if same {
            self.server = from;
        }
        same
    }

    pub(crate) async fn recv(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        loop {
            let (n, from) = self.socket.recv_from(buf).await?;
            if self.accept(from) {
                return Ok(n);
            }
        }
    }

    /// A datagram already waiting, if any.
    pub(crate) fn try_recv(&mut self, buf: &mut [u8]) -> Option<io::Result<usize>> {
        loop {
            match self.socket.try_recv_from(buf) {
                Ok((n, from)) if self.accept(from) => return Some(Ok(n)),
                Ok(_) => {}
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => return None,
                Err(error) => return Some(Err(error)),
            }
        }
    }
}
