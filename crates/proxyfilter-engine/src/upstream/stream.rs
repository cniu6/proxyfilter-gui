//! The boxed byte stream every engine receives from the upstream dial path.

use std::io;
use std::net::SocketAddr;
use std::pin::Pin;
use std::task::{Context, Poll};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf, ReadHalf, WriteHalf};
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::TcpStream;

/// Any ordered, bidirectional byte stream a hop can run over.
pub trait Io: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send + ?Sized> Io for T {}

enum StreamInner {
    /// Raw TCP uses Tokio's lock-free owned read/write halves when split.
    Tcp(TcpStream),
    /// Wrapped transports (TLS, Shadowsocks) share state through `BiLock`.
    Boxed(Box<dyn Io>),
}

/// Lock-free read half when backed by plain TCP, or `ReadHalf` otherwise.
pub enum UpstreamReadHalf {
    Tcp(OwnedReadHalf),
    Boxed(ReadHalf<Box<dyn Io>>),
}

/// Lock-free write half when backed by plain TCP, or `WriteHalf` otherwise.
pub enum UpstreamWriteHalf {
    Tcp(OwnedWriteHalf),
    Boxed(WriteHalf<Box<dyn Io>>),
}

impl AsyncRead for UpstreamReadHalf {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        match self.get_mut() {
            Self::Tcp(r) => Pin::new(r).poll_read(cx, buf),
            Self::Boxed(r) => Pin::new(r).poll_read(cx, buf),
        }
    }
}

impl AsyncWrite for UpstreamWriteHalf {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        match self.get_mut() {
            Self::Tcp(w) => Pin::new(w).poll_write(cx, buf),
            Self::Boxed(w) => Pin::new(w).poll_write(cx, buf),
        }
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match self.get_mut() {
            Self::Tcp(w) => Pin::new(w).poll_flush(cx),
            Self::Boxed(w) => Pin::new(w).poll_flush(cx),
        }
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match self.get_mut() {
            Self::Tcp(w) => Pin::new(w).poll_shutdown(cx),
            Self::Boxed(w) => Pin::new(w).poll_shutdown(cx),
        }
    }

    fn poll_write_vectored(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bufs: &[io::IoSlice<'_>],
    ) -> Poll<io::Result<usize>> {
        match self.get_mut() {
            Self::Tcp(w) => Pin::new(w).poll_write_vectored(cx, bufs),
            Self::Boxed(w) => Pin::new(w).poll_write_vectored(cx, bufs),
        }
    }

    fn is_write_vectored(&self) -> bool {
        match self {
            Self::Tcp(w) => w.is_write_vectored(),
            Self::Boxed(w) => w.is_write_vectored(),
        }
    }
}

/// A connected path to the end of an upstream route: possibly TLS-wrapped,
/// Shadowsocks-framed, or tunneled through several proxies. The addresses are
/// those of the TCP socket this machine actually dialed (the entry hop).
pub struct UpstreamStream {
    io: StreamInner,
    local: SocketAddr,
    peer: SocketAddr,
}

impl UpstreamStream {
    /// Wrap a freshly connected TCP socket.
    pub fn new(stream: TcpStream) -> io::Result<Self> {
        let (local, peer) = (stream.local_addr()?, stream.peer_addr()?);
        Ok(Self {
            io: StreamInner::Tcp(stream),
            local,
            peer,
        })
    }

    /// Split into independent read/write halves without `BiLock` contention on plain TCP.
    pub fn into_split(self) -> (UpstreamReadHalf, UpstreamWriteHalf) {
        match self.io {
            StreamInner::Tcp(stream) => {
                let (r, w) = stream.into_split();
                (UpstreamReadHalf::Tcp(r), UpstreamWriteHalf::Tcp(w))
            }
            StreamInner::Boxed(io) => {
                let (r, w) = tokio::io::split(io);
                (UpstreamReadHalf::Boxed(r), UpstreamWriteHalf::Boxed(w))
            }
        }
    }

    /// The socket itself when nothing wraps it.
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    pub(crate) fn tcp_ref(&self) -> Option<&TcpStream> {
        match &self.io {
            StreamInner::Tcp(s) => Some(s),
            StreamInner::Boxed(_) => None,
        }
    }

    pub(crate) fn tcp_mut(&mut self) -> Option<&mut TcpStream> {
        match &mut self.io {
            StreamInner::Tcp(s) => Some(s),
            StreamInner::Boxed(_) => None,
        }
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
        let boxed: Box<dyn Io> = match self.io {
            StreamInner::Tcp(stream) => Box::new(stream),
            StreamInner::Boxed(io) => io,
        };
        (boxed, self.local, self.peer)
    }

    pub(crate) fn from_parts(io: Box<dyn Io>, local: SocketAddr, peer: SocketAddr) -> Self {
        Self {
            io: StreamInner::Boxed(io),
            local,
            peer,
        }
    }
}

impl std::fmt::Debug for UpstreamStream {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("UpstreamStream").finish_non_exhaustive()
    }
}

impl AsyncRead for UpstreamStream {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        match &mut self.get_mut().io {
            StreamInner::Tcp(s) => Pin::new(s).poll_read(cx, buf),
            StreamInner::Boxed(s) => Pin::new(s).poll_read(cx, buf),
        }
    }
}

impl AsyncWrite for UpstreamStream {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        match &mut self.get_mut().io {
            StreamInner::Tcp(s) => Pin::new(s).poll_write(cx, buf),
            StreamInner::Boxed(s) => Pin::new(s).poll_write(cx, buf),
        }
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match &mut self.get_mut().io {
            StreamInner::Tcp(s) => Pin::new(s).poll_flush(cx),
            StreamInner::Boxed(s) => Pin::new(s).poll_flush(cx),
        }
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match &mut self.get_mut().io {
            StreamInner::Tcp(s) => Pin::new(s).poll_shutdown(cx),
            StreamInner::Boxed(s) => Pin::new(s).poll_shutdown(cx),
        }
    }

    fn poll_write_vectored(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bufs: &[io::IoSlice<'_>],
    ) -> Poll<io::Result<usize>> {
        match &mut self.get_mut().io {
            StreamInner::Tcp(s) => Pin::new(s).poll_write_vectored(cx, bufs),
            StreamInner::Boxed(s) => Pin::new(s).poll_write_vectored(cx, bufs),
        }
    }

    fn is_write_vectored(&self) -> bool {
        match &self.io {
            StreamInner::Tcp(s) => s.is_write_vectored(),
            StreamInner::Boxed(s) => s.is_write_vectored(),
        }
    }
}
