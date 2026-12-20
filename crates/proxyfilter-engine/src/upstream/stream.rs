//! The boxed byte stream every engine receives from the upstream dial path.

use std::io;
use std::net::SocketAddr;
use std::pin::Pin;
use std::task::{Context, Poll};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::TcpStream;

/// Any ordered, bidirectional byte stream a hop can run over.
pub trait Io: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send + ?Sized> Io for T {}

/// A connected path to the end of an upstream route: possibly TLS-wrapped,
/// Shadowsocks-framed, or tunneled through several proxies. The addresses are
/// those of the TCP socket this machine actually dialed (the entry hop).
pub struct UpstreamStream {
    io: Box<dyn Io>,
    local: SocketAddr,
    peer: SocketAddr,
}

impl UpstreamStream {
    /// Wrap a freshly connected TCP socket.
    pub fn new(stream: TcpStream) -> io::Result<Self> {
        let (local, peer) = (stream.local_addr()?, stream.peer_addr()?);
        Ok(Self {
            io: Box::new(stream),
            local,
            peer,
        })
    }

    /// Local address of the socket dialed to the entry hop.
    pub fn local_addr(&self) -> SocketAddr {
        self.local
    }

    /// Address of the entry hop.
    pub fn peer_addr(&self) -> SocketAddr {
        self.peer
    }

    pub(crate) fn into_parts(self) -> (Box<dyn Io>, SocketAddr, SocketAddr) {
        (self.io, self.local, self.peer)
    }

    pub(crate) fn from_parts(io: Box<dyn Io>, local: SocketAddr, peer: SocketAddr) -> Self {
        Self { io, local, peer }
    }
}

impl std::fmt::Debug for UpstreamStream {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("UpstreamStream").finish_non_exhaustive()
    }
}

impl AsyncRead for UpstreamStream {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        Pin::new(&mut self.io).poll_read(cx, buf)
    }
}

impl AsyncWrite for UpstreamStream {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.io).poll_write(cx, buf)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.io).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.io).poll_shutdown(cx)
    }

    fn poll_write_vectored(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bufs: &[io::IoSlice<'_>],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.io).poll_write_vectored(cx, bufs)
    }

    fn is_write_vectored(&self) -> bool {
        self.io.is_write_vectored()
    }
}
