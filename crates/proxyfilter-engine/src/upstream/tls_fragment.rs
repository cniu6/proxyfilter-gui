//! First-packet TLS ClientHello TCP segmentation for plaintext proxy nodes.
//!
//! Some middleboxes reset outbound TLS handshakes on plaintext TCP tunnels
//! when the entire ClientHello (including SNI) arrives inside a single TCP
//! segment. This wrapper leaves the wire bytes completely untouched — it never
//! splits or rewrites TLS records — and only splits the first outgoing
//! `ClientHello` write into the 5-byte record header followed by the remainder
//! after a short async pause. Non-TLS traffic and subsequent writes pass
//! through unchanged.

use std::future::Future;
use std::io;
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::time::Sleep;

/// Default gap between the 5-byte TLS record header and the rest of the
/// ClientHello so the OS/NIC emits two distinct TCP segments.
pub(crate) const DEFAULT_SPLIT_DELAY: Duration = Duration::from_millis(5);

enum State {
    Pending,
    Delaying(Pin<Box<Sleep>>),
    Passthrough,
}

/// Transparent byte-stream wrapper that splits only the initial outgoing TLS
/// ClientHello write across two TCP writes.
pub struct TlsFragmentIo<S> {
    inner: S,
    split_delay: Duration,
    state: State,
}

impl<S> TlsFragmentIo<S> {
    /// Wrap `inner` using [`DEFAULT_SPLIT_DELAY`].
    pub fn new(inner: S) -> Self {
        Self::with_delay(inner, DEFAULT_SPLIT_DELAY)
    }

    /// Wrap `inner` with an explicit pause between the two initial writes.
    pub fn with_delay(inner: S, split_delay: Duration) -> Self {
        Self {
            inner,
            split_delay,
            state: State::Pending,
        }
    }

    fn advance_after_first_write(&mut self) {
        if self.split_delay.is_zero() {
            self.state = State::Passthrough;
        } else {
            self.state = State::Delaying(Box::pin(tokio::time::sleep(self.split_delay)));
        }
    }
}

/// TLS Handshake record (0x16), version 0x03 0x00..=0x04, payload len >= 4,
/// HandshakeType::ClientHello (0x01).
fn is_tls_client_hello(buf: &[u8]) -> bool {
    buf.len() > 5
        && buf[0] == 0x16
        && buf[1] == 0x03
        && buf[2] <= 0x04
        && u16::from_be_bytes([buf[3], buf[4]]) >= 4
        && buf[5] == 0x01
}

/// A caller may emit the 5-byte TLS record header as its own first write.
fn is_tls_record_header_prefix(buf: &[u8]) -> bool {
    buf.len() <= 5 && buf[0] == 0x16 && (buf.len() < 2 || buf[1] == 0x03)
}

impl<S: AsyncRead + Unpin> AsyncRead for TlsFragmentIo<S> {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        Pin::new(&mut self.get_mut().inner).poll_read(cx, buf)
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for TlsFragmentIo<S> {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        let me = self.get_mut();
        loop {
            match &mut me.state {
                State::Passthrough => {
                    return Pin::new(&mut me.inner).poll_write(cx, buf);
                }
                State::Delaying(sleep) => match sleep.as_mut().poll(cx) {
                    Poll::Pending => return Poll::Pending,
                    Poll::Ready(()) => {
                        me.state = State::Passthrough;
                    }
                },
                State::Pending => {
                    if buf.is_empty() {
                        return Pin::new(&mut me.inner).poll_write(cx, buf);
                    }
                    if is_tls_client_hello(buf) {
                        let poll = Pin::new(&mut me.inner).poll_write(cx, &buf[..5]);
                        if matches!(poll, Poll::Ready(Ok(n)) if n > 0) {
                            me.advance_after_first_write();
                        }
                        return poll;
                    }
                    if is_tls_record_header_prefix(buf) {
                        let poll = Pin::new(&mut me.inner).poll_write(cx, buf);
                        if matches!(poll, Poll::Ready(Ok(n)) if n > 0) {
                            me.advance_after_first_write();
                        }
                        return poll;
                    }
                    me.state = State::Passthrough;
                }
            }
        }
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.get_mut().inner).poll_flush(cx)
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.get_mut().inner).poll_shutdown(cx)
    }

    fn poll_write_vectored(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bufs: &[io::IoSlice<'_>],
    ) -> Poll<io::Result<usize>> {
        if matches!(self.state, State::Passthrough) {
            return Pin::new(&mut self.get_mut().inner).poll_write_vectored(cx, bufs);
        }
        let Some(first) = bufs.iter().find(|slice| !slice.is_empty()) else {
            return Poll::Ready(Ok(0));
        };
        self.poll_write(cx, first)
    }

    fn is_write_vectored(&self) -> bool {
        matches!(self.state, State::Passthrough) && self.inner.is_write_vectored()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::IoSlice;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::{TcpListener, TcpStream};

    fn sample_client_hello(legacy_minor: u8, sni: &[u8]) -> Vec<u8> {
        let mut body = Vec::new();
        // ClientHello header: type(1) + len(3 placeholder)
        body.push(0x01);
        body.extend_from_slice(&[0, 0, 0]);
        // legacy_version + 32B random + empty session id + one cipher suite + null compression
        body.extend_from_slice(&[0x03, legacy_minor]);
        body.extend_from_slice(&[0x42; 32]);
        body.push(0);
        body.extend_from_slice(&[0x00, 0x02, 0x13, 0x01]);
        body.extend_from_slice(&[0x01, 0x00]);
        // Minimal SNI extension
        let sni_len = sni.len() as u16;
        let list_len = sni_len + 3;
        let ext_len = list_len + 2;
        body.extend_from_slice(&(ext_len + 4).to_be_bytes());
        body.extend_from_slice(&0u16.to_be_bytes());
        body.extend_from_slice(&ext_len.to_be_bytes());
        body.extend_from_slice(&list_len.to_be_bytes());
        body.push(0x00);
        body.extend_from_slice(&sni_len.to_be_bytes());
        body.extend_from_slice(sni);

        let hs_len = body.len() - 4;
        body[1] = ((hs_len >> 16) & 0xff) as u8;
        body[2] = ((hs_len >> 8) & 0xff) as u8;
        body[3] = (hs_len & 0xff) as u8;

        let mut record = Vec::with_capacity(5 + body.len());
        record.extend_from_slice(&[0x16, 0x03, 0x01]);
        record.extend_from_slice(&(body.len() as u16).to_be_bytes());
        record.extend_from_slice(&body);
        record
    }

    async fn tcp_pair() -> (TcpStream, TcpStream) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (client, server) =
            tokio::try_join!(TcpStream::connect(addr), async { listener.accept().await }).unwrap();
        let _ = client.set_nodelay(true);
        (client, server.0)
    }

    #[tokio::test]
    async fn tls12_and_tls13_client_hello_split_into_5_byte_header_and_rest() {
        for legacy_minor in [0x03u8, 0x04u8] {
            let hello = sample_client_hello(legacy_minor, b"example.test");
            let (client, mut server) = tcp_pair().await;
            let mut wrapped = TlsFragmentIo::new(client);
            let next_write = std::sync::Arc::new(tokio::sync::Notify::new());
            let next_write_task = next_write.clone();

            let hello_copy = hello.clone();
            let writer = tokio::spawn(async move {
                wrapped.write_all(&hello_copy).await.unwrap();
                wrapped.flush().await.unwrap();
                // Wait until the server confirms the two ClientHello segments so
                // TCP loopback does not coalesce the follow-up record with them.
                next_write_task.notified().await;
                let follow = [0x16, 0x03, 0x03, 0x00, 0x05, 0x01, 0xaa, 0xbb, 0xcc, 0xdd];
                wrapped.write_all(&follow).await.unwrap();
                wrapped.flush().await.unwrap();
            });

            let mut first = [0u8; 512];
            let n1 = server.read(&mut first).await.unwrap();
            assert_eq!(n1, 5, "first read must be the 5-byte TLS record header");

            let mut second = [0u8; 512];
            let n2 = server.read(&mut second).await.unwrap();
            assert_eq!(n2, hello.len() - 5);

            let mut joined = Vec::from(&first[..n1]);
            joined.extend_from_slice(&second[..n2]);
            assert_eq!(joined, hello);

            next_write.notify_one();
            let mut follow = [0u8; 64];
            let n3 = server.read(&mut follow).await.unwrap();
            assert_eq!(
                &follow[..n3],
                &[0x16, 0x03, 0x03, 0x00, 0x05, 0x01, 0xaa, 0xbb, 0xcc, 0xdd]
            );
            writer.await.unwrap();
        }
    }

    #[tokio::test]
    async fn non_tls_payload_passes_through_without_split_or_delay() {
        for payload in [
            b"GET / HTTP/1.1\r\nHost: example.test\r\n\r\n".as_slice(),
            b"SSH-2.0-OpenSSH_9.0\r\n".as_slice(),
        ] {
            let (client, mut server) = tcp_pair().await;
            let mut wrapped = TlsFragmentIo::with_delay(client, Duration::from_secs(5));
            let start = tokio::time::Instant::now();
            wrapped.write_all(payload).await.unwrap();
            wrapped.flush().await.unwrap();
            assert!(start.elapsed() < Duration::from_millis(500));

            let mut buf = [0u8; 256];
            let n = server.read(&mut buf).await.unwrap();
            assert_eq!(&buf[..n], payload);
        }
    }

    #[tokio::test]
    async fn header_only_first_write_keeps_bytes_exact_and_splits_from_body() {
        let hello = sample_client_hello(0x03, b"split.example");
        let (client, mut server) = tcp_pair().await;
        let mut wrapped = TlsFragmentIo::new(client);

        let hello_copy = hello.clone();
        let writer = tokio::spawn(async move {
            wrapped.write_all(&hello_copy[..5]).await.unwrap();
            wrapped.flush().await.unwrap();
            wrapped.write_all(&hello_copy[5..]).await.unwrap();
            wrapped.flush().await.unwrap();
        });

        let mut first = [0u8; 64];
        let n1 = server.read(&mut first).await.unwrap();
        assert_eq!(n1, 5);
        let mut second = [0u8; 512];
        let n2 = server.read(&mut second).await.unwrap();
        assert_eq!(n2, hello.len() - 5);
        let mut joined = Vec::from(&first[..n1]);
        joined.extend_from_slice(&second[..n2]);
        assert_eq!(joined, hello);
        writer.await.unwrap();
    }

    #[tokio::test]
    async fn vectored_client_hello_write_splits_first_5_bytes() {
        let hello = sample_client_hello(0x03, b"vec.example");
        let (client, mut server) = tcp_pair().await;
        let mut wrapped = TlsFragmentIo::new(client);

        let hello_copy = hello.clone();
        let writer = tokio::spawn(async move {
            let mut offset = 0;
            let slices = [
                IoSlice::new(&hello_copy[..12]),
                IoSlice::new(&hello_copy[12..]),
            ];
            let n = wrapped.write_vectored(&slices).await.unwrap();
            assert_eq!(n, 5);
            offset += n;
            wrapped.write_all(&hello_copy[offset..]).await.unwrap();
            wrapped.flush().await.unwrap();
        });

        let mut first = [0u8; 64];
        let n1 = server.read(&mut first).await.unwrap();
        assert_eq!(n1, 5);
        let mut rest = Vec::new();
        while rest.len() < hello.len() - 5 {
            let mut chunk = [0u8; 256];
            let n = server.read(&mut chunk).await.unwrap();
            assert!(n > 0);
            rest.extend_from_slice(&chunk[..n]);
        }
        let mut joined = Vec::from(&first[..n1]);
        joined.extend_from_slice(&rest);
        assert_eq!(joined, hello);
        writer.await.unwrap();
    }
}
