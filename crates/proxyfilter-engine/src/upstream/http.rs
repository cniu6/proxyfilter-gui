//! HTTP `CONNECT` through an upstream proxy, with optional Basic credentials.

use super::{base64, Credentials};
use anyhow::{bail, ensure, Context, Result};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

/// Largest response head accepted from a proxy.
pub const MAX_HEAD: usize = 8 * 1024;
/// Interim (1xx) responses tolerated before the final status.
const MAX_INTERIM: usize = 4;

/// Validate a bare host (domain or IP literal without IPv6 brackets) before
/// placing it in an HTTP `CONNECT` request line or `Host` header.
fn validate_host(host: &str) -> Result<()> {
    ensure!(!host.is_empty(), "empty HTTP CONNECT host");
    ensure!(
        host.bytes().all(|b| b.is_ascii_graphic()
            && !matches!(b, b'/' | b'\\' | b'@' | b'?' | b'#' | b'[' | b']')),
        "invalid HTTP CONNECT host"
    );
    Ok(())
}

/// `host` is a bare name or address (no IPv6 brackets).
fn authority(host: &str, port: u16) -> String {
    if host.contains(':') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    }
}

/// The request head, including the Basic header when `auth` is set. Never log it.
pub(crate) fn request(auth: Option<Credentials<'_>>, host: &str, port: u16) -> Result<String> {
    validate_host(host)?;
    let authority = authority(host, port);
    let mut head = format!("CONNECT {authority} HTTP/1.1\r\nHost: {authority}\r\n");
    if let Some(auth) = auth {
        let token = base64(format!("{}:{}", auth.username, auth.password).as_bytes());
        head.push_str(&format!("Proxy-Authorization: Basic {token}\r\n"));
    }
    head.push_str("\r\n");
    Ok(head)
}

/// Ask the proxy on `stream` to tunnel to `host:port`. Reads one byte at a
/// time, so no byte after the response head (a server-first protocol's banner)
/// is consumed.
pub async fn connect<S>(
    stream: &mut S,
    auth: Option<Credentials<'_>>,
    host: &str,
    port: u16,
) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let req = request(auth, host, port)?;
    stream.write_all(req.as_bytes()).await?;
    stream.flush().await?;
    let mut head = Vec::with_capacity(256);
    let mut byte = [0u8; 1];
    for _ in 0..=MAX_INTERIM {
        head.clear();
        while !head.ends_with(b"\r\n\r\n") {
            ensure!(head.len() < MAX_HEAD, "HTTP proxy response too large");
            stream.read_exact(&mut byte).await?;
            head.push(byte[0]);
        }
        let line = head.split(|b| *b == b'\n').next().unwrap_or_default();
        let line = std::str::from_utf8(line).context("invalid HTTP status line")?;
        let mut parts = line.trim_end().splitn(3, ' ');
        ensure!(
            matches!(parts.next(), Some("HTTP/1.0" | "HTTP/1.1")),
            "invalid upstream HTTP version"
        );
        let code = parts.next().context("missing HTTP status")?;
        ensure!(
            code.len() == 3 && code.bytes().all(|c| c.is_ascii_digit()),
            "malformed HTTP status"
        );
        match code.parse::<u16>()? {
            200..=299 => return Ok(()),
            100 | 102 | 103 => continue,
            407 => bail!("HTTP proxy requires valid credentials (407)"),
            other => bail!("HTTP proxy rejected CONNECT ({other})"),
        }
    }
    bail!("too many interim responses from HTTP proxy")
}
