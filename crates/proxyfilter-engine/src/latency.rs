//! Time a request to the shared test address through an already open tunnel.
//!
//! The same request is sent twice on one connection and the second one is
//! timed. The first pays for the proxy and TLS handshakes, which differ a lot
//! between protocols, so the reported number is the round trip to the site
//! through the node and can be compared across nodes.

use crate::upstream::{tls, UpstreamStream};
use anyhow::{bail, ensure, Result};
use proxyfilter_core::LatencyTarget;
use std::time::{Duration, Instant};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

/// Largest response head read from the test site.
const MAX_HEAD: usize = 32 * 1024;

/// `tunnel` must already reach `target.host:target.port`. Any HTTP status
/// counts: a redirect or an error page still proves the site answered. The
/// caller enforces the overall deadline.
pub async fn request_delay(tunnel: UpstreamStream, target: &LatencyTarget) -> Result<Duration> {
    let (mut io, _, _) = tunnel.into_parts();
    if target.tls {
        io = tls::connect(io, &target.host, false).await?;
    }
    let host = if target.host.contains(':') {
        format!("[{}]", target.host)
    } else {
        target.host.clone()
    };
    let default_port = if target.tls { 443 } else { 80 };
    let authority = if target.port == default_port {
        host
    } else {
        format!("{host}:{}", target.port)
    };
    let request = format!(
        "HEAD {} HTTP/1.1\r\nHost: {authority}\r\nUser-Agent: ProxyFilterGUI\r\nConnection: keep-alive\r\n\r\n",
        target.path
    );
    let (first, keep_alive) = round_trip(&mut io, request.as_bytes()).await?;
    if keep_alive {
        // A site that drops the connection anyway has still answered once.
        if let Ok((second, _)) = round_trip(&mut io, request.as_bytes()).await {
            return Ok(second);
        }
    }
    Ok(first)
}

/// Send `request` and read one response head, timing both. Also reports
/// whether the server leaves the connection open for another request.
async fn round_trip<S>(io: &mut S, request: &[u8]) -> Result<(Duration, bool)>
where
    S: AsyncRead + AsyncWrite + Unpin + ?Sized,
{
    let start = Instant::now();
    io.write_all(request).await?;
    io.flush().await?;
    let mut head = Vec::new();
    let mut chunk = [0u8; 2048];
    let end = loop {
        if let Some(end) = head.windows(4).position(|w| w == b"\r\n\r\n") {
            break end;
        }
        ensure!(head.len() < MAX_HEAD, "response head is too large");
        let read = io.read(&mut chunk).await?;
        if read == 0 {
            bail!("the test site closed the connection");
        }
        head.extend_from_slice(&chunk[..read]);
    };
    let elapsed = start.elapsed();
    ensure!(head.starts_with(b"HTTP/1."), "not an HTTP response");
    let text = String::from_utf8_lossy(&head[..end]).to_ascii_lowercase();
    // A HEAD reply carries no body; anything after the head would be read as
    // the next reply, so such a connection is not reused.
    let keep_alive = head.len() == end + 4
        && text.starts_with("http/1.1")
        && !text.lines().any(|line| {
            line.strip_prefix("connection:")
                .is_some_and(|value| value.trim() == "close")
        });
    Ok((elapsed, keep_alive))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::{TcpListener, TcpStream};

    fn target(port: u16) -> LatencyTarget {
        LatencyTarget::parse(&format!("http://127.0.0.1:{port}/ping")).unwrap()
    }

    /// Serve one connection, answering each request after its own delay.
    async fn site(
        replies: Vec<(u64, &'static str)>,
    ) -> (u16, tokio::task::JoinHandle<Vec<String>>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let task = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut seen = Vec::new();
            for (delay, reply) in replies {
                let mut request = Vec::new();
                while !request.ends_with(b"\r\n\r\n") {
                    request.push(stream.read_u8().await.unwrap());
                }
                seen.push(String::from_utf8(request).unwrap());
                tokio::time::sleep(Duration::from_millis(delay)).await;
                stream.write_all(reply.as_bytes()).await.unwrap();
            }
            seen
        });
        (port, task)
    }

    async fn measure(port: u16) -> Result<Duration> {
        let stream = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        request_delay(UpstreamStream::new(stream).unwrap(), &target(port)).await
    }

    #[tokio::test]
    async fn the_second_request_on_the_connection_is_the_one_timed() {
        let ok = "HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n";
        let (port, seen) = site(vec![(400, ok), (0, ok)]).await;
        let delay = measure(port).await.unwrap();
        assert!(delay < Duration::from_millis(300), "{delay:?}");
        let seen = seen.await.unwrap();
        assert_eq!(seen.len(), 2);
        assert!(
            seen[0].starts_with("HEAD /ping HTTP/1.1\r\n"),
            "{}",
            seen[0]
        );
        assert!(seen[0].contains(&format!("Host: 127.0.0.1:{port}\r\n")));
    }

    #[tokio::test]
    async fn a_closing_site_is_timed_on_its_only_answer() {
        let reply = "HTTP/1.1 302 Found\r\nConnection: close\r\n\r\n";
        let (port, _seen) = site(vec![(50, reply)]).await;
        let delay = measure(port).await.unwrap();
        assert!(delay >= Duration::from_millis(50), "{delay:?}");
    }

    #[tokio::test]
    async fn silence_or_a_non_http_answer_is_a_failure() {
        let (port, _seen) = site(vec![(0, "SSH-2.0-test\r\n\r\n")]).await;
        assert!(measure(port).await.is_err());
        let (port, _seen) = site(vec![(0, "")]).await;
        assert!(measure(port).await.is_err());
    }
}
