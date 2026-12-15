//! Single-purpose HTTP endpoint for the explicitly enabled manual PAC mode.
//! No request from this handler is passed to the forward proxy.

use anyhow::{ensure, Context, Result};
use proxyfilter_core::pac::local_pac;
use std::io::ErrorKind;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::time::timeout;

const MAX_HEAD: usize = 4096;
const DEADLINE: Duration = Duration::from_secs(3);
const INVALID: &[u8] = b"HTTP/1.1 400 Bad Request\r\nCache-Control: no-store\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";

/// Handle a single local GET, never a tunnel. The listener dispatches here
/// before consuming any bytes, and only for the opt-in PAC mode.
pub(super) async fn serve(mut client: TcpStream) -> Result<()> {
    let local = client.local_addr()?;
    ensure!(
        local.ip().is_loopback() && client.peer_addr()?.ip().is_loopback(),
        "PAC 仅允许本机回环连接"
    );
    // One deadline for the entire exchange, not per byte: a slow sender cannot
    // retain a listener slot by repeatedly writing incomplete lines.
    timeout(DEADLINE, respond(&mut client, &local.to_string()))
        .await
        .context("PAC 请求超时")?
}

async fn respond(client: &mut TcpStream, authority: &str) -> Result<()> {
    if read_request(client, authority).await? {
        let body = local_pac(authority)?;
        let response = format!(
            "HTTP/1.1 200 OK\r\n\
             Content-Type: application/x-ns-proxy-autoconfig\r\n\
             Content-Length: {}\r\n\
             Cache-Control: no-store\r\n\
             X-Content-Type-Options: nosniff\r\n\
             Connection: close\r\n\r\n{body}",
            body.len()
        );
        client.write_all(response.as_bytes()).await?;
    } else {
        client.write_all(INVALID).await?;
    }
    client.shutdown().await?;
    Ok(())
}

async fn read_request(client: &mut TcpStream, authority: &str) -> std::io::Result<bool> {
    let mut buffer = [0; MAX_HEAD];
    let mut size: usize = 0;
    while size < MAX_HEAD {
        let start = size.saturating_sub(3);
        let n = client.read(&mut buffer[size..]).await?;
        if n == 0 {
            return Ok(false);
        }
        size += n;
        if let Some(end) = buffer[start..size]
            .windows(4)
            .position(|s| s == b"\r\n\r\n")
        {
            // Reject coalesced bodies and pipelining, including unread bytes
            // already queued after a head exactly filling the buffer.
            if start + end + 4 != size || !valid_head(&buffer[..size - 4], authority) {
                return Ok(false);
            }
            return match client.try_read(&mut [0]) {
                Ok(n) => Ok(n == 0),
                Err(err) if err.kind() == ErrorKind::WouldBlock => Ok(true),
                Err(err) => Err(err),
            };
        }
    }
    Ok(false)
}

fn valid_head(raw: &[u8], authority: &str) -> bool {
    let Ok(text) = std::str::from_utf8(raw) else {
        return false;
    };
    let mut lines = text.split("\r\n");
    if lines.next() != Some("GET /proxy.pac HTTP/1.1") {
        return false;
    }
    let mut host = false;
    for line in lines {
        let Some((name, value)) = line.split_once(':') else {
            return false;
        };
        if name.is_empty()
            || !name
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&c))
            || value.bytes().any(|c| c.is_ascii_control() && c != b'\t')
        {
            return false;
        }
        let value = value.trim_matches([' ', '\t']);
        match name.to_ascii_lowercase().as_str() {
            "host" => {
                if host || value != authority {
                    return false;
                }
                host = true;
            }
            // Only unframed, bodyless requests. No protocol switching, interim
            // responses or connection-specific reinterpretation of headers.
            "content-length" | "transfer-encoding" | "trailer" | "expect" | "upgrade" => {
                return false
            }
            "connection"
                if !value.eq_ignore_ascii_case("close")
                    && !value.eq_ignore_ascii_case("keep-alive") =>
            {
                return false
            }
            _ => {}
        }
    }
    host
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::TcpListener;

    const GET: &str = "GET /proxy.pac HTTP/1.1\r\n";

    #[test]
    fn host_must_identify_exact_listener_once() {
        let target = "[::1]:17890";
        assert!(valid_head(
            format!("{GET}hOsT:\t{target} ").as_bytes(),
            target
        ));
        for host in [
            "::1:17890",
            "[::1]",
            "[::1]:17891",
            "localhost:17890",
            "x.test:17890",
            "[::1]:17890, x.test",
        ] {
            assert!(!valid_head(format!("{GET}Host: {host}").as_bytes(), target));
        }
        for line in [
            "Host: [::1]:17890",
            "HOST: [::1]:17890",
            "X: foo\nHost: x.test",
            "Host : [::1]:17890",
            " bad: folded",
            "Expect: 100-continue",
            "Connection: upgrade",
            "Transfer-Encoding: chunked",
            "Content-Length: 0",
            "X:\0",
        ] {
            assert!(!valid_head(
                format!("{GET}Host: {target}\r\n{line}").as_bytes(),
                target
            ));
        }
    }

    async fn pair() -> (TcpStream, TcpStream, String) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let client = TcpStream::connect(addr).await.unwrap();
        let (server, _) = listener.accept().await.unwrap();
        (client, server, addr.to_string())
    }

    #[tokio::test]
    async fn fragmented_request_returns_only_the_local_script_then_eof() {
        let (mut client, server, addr) = pair().await;
        let task = tokio::spawn(serve(server));
        for part in [
            GET,
            "Host: ",
            &addr,
            "\r\nConnection: keep-alive\r\n\r",
            "\n",
        ] {
            client.write_all(part.as_bytes()).await.unwrap();
            tokio::task::yield_now().await;
        }
        let mut reply = String::new();
        timeout(DEADLINE, client.read_to_string(&mut reply))
            .await
            .unwrap()
            .unwrap();
        task.await.unwrap().unwrap();
        let (head, body) = reply.split_once("\r\n\r\n").unwrap();
        assert!(head.starts_with("HTTP/1.1 200 OK\r\n"));
        assert!(head.contains("Content-Type: application/x-ns-proxy-autoconfig\r\n"));
        assert!(head.contains("Cache-Control: no-store\r\n"));
        assert!(head.contains(&format!("Content-Length: {}\r\n", body.len())));
        assert_eq!(body, local_pac(&addr).unwrap());
    }

    #[tokio::test]
    async fn no_script_for_wrong_path_body_oversize_or_pipelining() {
        for template in [
            "GET http://@/proxy.pac HTTP/1.1\r\nHost: @\r\n\r\n",
            "GET /proxy.pac?x HTTP/1.1\r\nHost: @\r\n\r\n",
            "POST /proxy.pac HTTP/1.1\r\nHost: @\r\n\r\n",
            "GET /proxy.pac HTTP/1.1\r\n\r\n",
            "GET /proxy.pac HTTP/1.1\r\nHost: @\r\nContent-Length: 1\r\n\r\nx",
            "GET /proxy.pac HTTP/1.1\r\nHost: @\r\n\r\nGET /proxy.pac HTTP/1.1\r\nHost: @\r\n\r\n",
            &"G".repeat(MAX_HEAD),
        ] {
            let (mut client, server, addr) = pair().await;
            client
                .write_all(template.replace('@', &addr).as_bytes())
                .await
                .unwrap();
            client.shutdown().await.unwrap();
            serve(server).await.unwrap();
            let mut reply = Vec::new();
            timeout(DEADLINE, client.read_to_end(&mut reply))
                .await
                .unwrap()
                .unwrap();
            assert_eq!(reply, INVALID);
        }
    }

    #[tokio::test]
    async fn stalled_partial_request_releases_the_socket() {
        let (mut client, server, _) = pair().await;
        client.write_all(b"GET /proxy.pac").await.unwrap();
        assert!(timeout(DEADLINE + Duration::from_secs(2), serve(server))
            .await
            .unwrap()
            .is_err());
        assert_eq!(client.read(&mut [0]).await.unwrap(), 0);
    }
}
