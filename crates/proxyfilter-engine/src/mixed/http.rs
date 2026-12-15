//! Both sides retain their BufReader during relay, including early tunnel bytes.

use super::{Command, Endpoint, Request};
use anyhow::{bail, ensure, Context, Result};
use std::net::Ipv6Addr;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;

const HEAD_LIMIT: u64 = 16 * 1024;

async fn read_head(stream: &mut BufReader<TcpStream>) -> Result<String> {
    let mut limited = stream.take(HEAD_LIMIT);
    let mut line = Vec::new();
    let mut first = None;
    loop {
        line.clear();
        let n = limited.read_until(b'\n', &mut line).await?;
        ensure!(
            n >= 2 && line.ends_with(b"\r\n"),
            "truncated or oversized HTTP header"
        );
        line.truncate(n - 2);
        ensure!(
            line.iter().all(|&c| !c.is_ascii_control() || c == b'\t'),
            "invalid HTTP control character"
        );
        if line.is_empty() {
            return first.context("empty HTTP request or response");
        }
        if first.is_none() {
            first = Some(std::str::from_utf8(&line)?.to_owned());
        } else {
            let colon = line
                .iter()
                .position(|&c| c == b':')
                .context("invalid HTTP header")?;
            ensure!(
                colon > 0
                    && line[..colon]
                        .iter()
                        .all(|&c| c.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&c)),
                "invalid HTTP header name"
            );
        }
    }
}

fn authority(value: &str) -> Result<Endpoint> {
    let (host, port) = value
        .rsplit_once(':')
        .context("CONNECT requires host:port")?;
    ensure!(
        port.bytes().all(|c| c.is_ascii_digit()),
        "invalid CONNECT port"
    );
    let port = port.parse()?;
    ensure!(port != 0, "zero CONNECT port");
    if let Some(inner) = host.strip_prefix('[').and_then(|h| h.strip_suffix(']')) {
        inner.parse::<Ipv6Addr>()?;
        Endpoint::new(inner, port)
    } else {
        ensure!(
            !host.contains(':'),
            "IPv6 CONNECT targets must be bracketed"
        );
        Endpoint::new(host, port)
    }
}

pub(super) async fn request(stream: &mut BufReader<TcpStream>) -> Result<Request> {
    let first = read_head(stream).await?;
    let mut fields = first.split(' ');
    ensure!(
        fields.next() == Some("CONNECT"),
        "only HTTP CONNECT supported"
    );
    let target = authority(fields.next().context("missing CONNECT authority")?)?;
    ensure!(
        matches!(fields.next(), Some("HTTP/1.0" | "HTTP/1.1")) && fields.next().is_none(),
        "invalid CONNECT request line"
    );
    Ok(Request {
        command: Command::HttpConnect,
        target,
    })
}

pub(super) async fn upstream(stream: &mut BufReader<TcpStream>, target: &Endpoint) -> Result<()> {
    let authority = if target.host.contains(':') {
        format!("[{}]:{}", target.host, target.port)
    } else {
        format!("{}:{}", target.host, target.port)
    };
    let request = format!("CONNECT {authority} HTTP/1.1\r\nHost: {authority}\r\n\r\n");
    stream.write_all(request.as_bytes()).await?;
    // Bound the number of informational responses independently of the dial timeout.
    for _ in 0..5 {
        let status = read_head(stream).await?;
        let mut parts = status.splitn(3, ' ');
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
            code => bail!("HTTP proxy rejected CONNECT ({code})"),
        }
    }
    bail!("too many interim responses from HTTP proxy")
}
