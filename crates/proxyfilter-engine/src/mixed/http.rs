//! Both sides retain their BufReader during relay, including early tunnel bytes.

use super::protocol::same_secret;
use super::{Command, Endpoint, Request};
use anyhow::{bail, ensure, Context, Result};
use proxyfilter_core::PortAuth;
use std::net::Ipv6Addr;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};
use tokio::net::TcpStream;

const HEAD_LIMIT: u64 = 16 * 1024;

async fn read_head_lines(stream: &mut BufReader<TcpStream>) -> Result<(String, Vec<String>)> {
    let mut limited = stream.take(HEAD_LIMIT);
    let mut line = Vec::new();
    let mut first = None;
    let mut headers = Vec::new();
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
            let first = first.context("empty HTTP request or response")?;
            return Ok((first, headers));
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
            headers.push(std::str::from_utf8(&line)?.to_owned());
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

fn authority_default_http(value: &str) -> Result<Endpoint> {
    ensure!(!value.is_empty(), "empty HTTP authority");
    ensure!(!value.contains('@'), "userinfo in proxy URI is unsupported");
    if let Some(rest) = value.strip_prefix('[') {
        let close = rest.find(']').context("unclosed IPv6 bracket")?;
        let inner = &rest[..close];
        inner.parse::<Ipv6Addr>()?;
        let tail = &rest[close + 1..];
        let port = if tail.is_empty() {
            80
        } else if let Some(p) = tail.strip_prefix(':') {
            ensure!(
                !p.is_empty() && p.bytes().all(|c| c.is_ascii_digit()),
                "invalid HTTP port"
            );
            let parsed = p.parse::<u16>()?;
            ensure!(parsed != 0, "zero HTTP port");
            parsed
        } else {
            bail!("invalid IPv6 authority suffix");
        };
        Endpoint::new(inner, port)
    } else if let Some((host, p)) = value.rsplit_once(':') {
        ensure!(!host.contains(':'), "IPv6 HTTP targets must be bracketed");
        ensure!(
            !p.is_empty() && p.bytes().all(|c| c.is_ascii_digit()),
            "invalid HTTP port"
        );
        let parsed = p.parse::<u16>()?;
        ensure!(parsed != 0, "zero HTTP port");
        Endpoint::new(host, parsed)
    } else {
        Endpoint::new(value, 80)
    }
}

fn parse_plain_http_uri(raw: &str) -> Result<(Endpoint, String)> {
    ensure!(
        raw.as_bytes()
            .get(..7)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case(b"http://")),
        "plain HTTP proxy requires absolute http:// URI"
    );
    let rest = &raw[7..];
    let cut = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let auth_part = &rest[..cut];
    let target = authority_default_http(auth_part)?;
    let tail = &rest[cut..];
    let without_fragment = tail.split('#').next().unwrap_or("");
    let origin_target = if without_fragment.is_empty() {
        "/".to_owned()
    } else if without_fragment.starts_with('/') {
        without_fragment.to_owned()
    } else {
        format!("/{without_fragment}")
    };
    Ok((target, origin_target))
}

fn build_origin_request(
    method: &str,
    origin_target: &str,
    version: &str,
    target: &Endpoint,
    headers: &[String],
) -> Vec<u8> {
    let mut out = String::with_capacity(256);
    out.push_str(method);
    out.push(' ');
    out.push_str(origin_target);
    out.push(' ');
    out.push_str(version);
    out.push_str("\r\n");

    let mut dynamic_hop: Vec<String> = Vec::new();
    for line in headers {
        if let Some((name, value)) = line.split_once(':') {
            if name.eq_ignore_ascii_case("connection") {
                for token in value.split(',') {
                    let token = token.trim().to_ascii_lowercase();
                    if !token.is_empty() && token != "host" {
                        dynamic_hop.push(token);
                    }
                }
            }
        }
    }

    let mut has_host = false;
    for line in headers {
        let Some((name, _)) = line.split_once(':') else {
            continue;
        };
        let lower = name.to_ascii_lowercase();
        if matches!(
            lower.as_str(),
            "proxy-connection"
                | "proxy-authorization"
                | "proxy-authenticate"
                | "connection"
                | "keep-alive"
                | "upgrade"
                | "te"
                | "trailer"
        ) || dynamic_hop.iter().any(|h| h == &lower)
        {
            continue;
        }
        if lower == "host" {
            has_host = true;
        }
        out.push_str(line);
        out.push_str("\r\n");
    }

    if !has_host {
        let host_val = if target.host.contains(':') {
            if target.port == 80 {
                format!("[{}]", target.host)
            } else {
                format!("[{}]:{}", target.host, target.port)
            }
        } else if target.port == 80 {
            target.host.clone()
        } else {
            format!("{}:{}", target.host, target.port)
        };
        out.push_str("Host: ");
        out.push_str(&host_val);
        out.push_str("\r\n");
    }
    // Force close so keep-alive clients do not pipeline a second origin onto this tunnel.
    out.push_str("Connection: close\r\n\r\n");
    out.into_bytes()
}

/// The request lacked the port's password or had a wrong one.
#[derive(Debug)]
pub(super) struct Unauthorized;

impl std::fmt::Display for Unauthorized {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("wrong or missing proxy password")
    }
}

impl std::error::Error for Unauthorized {}

fn authorized(headers: &[String], auth: &PortAuth) -> bool {
    let expected = crate::upstream::basic_token(&auth.username, &auth.password);
    headers.iter().any(|line| {
        line.split_once(':').is_some_and(|(name, value)| {
            let mut parts = value.split_ascii_whitespace();
            name.eq_ignore_ascii_case("proxy-authorization")
                && parts
                    .next()
                    .is_some_and(|s| s.eq_ignore_ascii_case("basic"))
                && parts
                    .next()
                    .is_some_and(|token| same_secret(token.as_bytes(), expected.as_bytes()))
                && parts.next().is_none()
        })
    })
}

pub(super) async fn request(
    stream: &mut BufReader<TcpStream>,
    auth: Option<&PortAuth>,
) -> Result<Request> {
    let (first, headers) = read_head_lines(stream).await?;
    let mut fields = first.split(' ');
    let method = fields.next().context("missing HTTP method")?;
    let raw_target = fields.next().context("missing HTTP request target")?;
    let version = fields.next().context("missing HTTP version")?;
    ensure!(
        matches!(version, "HTTP/1.0" | "HTTP/1.1") && fields.next().is_none(),
        "invalid HTTP request line"
    );
    ensure!(
        !raw_target.is_empty() && raw_target.bytes().all(|b| b.is_ascii_graphic()),
        "invalid HTTP request target"
    );

    if auth.is_some_and(|auth| !authorized(&headers, auth)) {
        return Err(Unauthorized.into());
    }

    if method == "CONNECT" {
        let target = authority(raw_target)?;
        return Ok(Request {
            command: Command::HttpConnect,
            target,
            initial_payload: Vec::new(),
        });
    }

    ensure!(
        matches!(
            method,
            "GET" | "POST" | "PUT" | "DELETE" | "HEAD" | "PATCH" | "OPTIONS"
        ),
        "unsupported HTTP proxy method"
    );
    let (target, origin_target) = parse_plain_http_uri(raw_target)?;
    let initial_payload = build_origin_request(method, &origin_target, version, &target, &headers);
    Ok(Request {
        command: Command::HttpPlain,
        target,
        initial_payload,
    })
}

#[cfg(test)]
mod tests {
    use super::{authorized, parse_plain_http_uri};
    use proxyfilter_core::PortAuth;

    #[test]
    fn plain_http_uri_rejects_multibyte_utf8_at_byte_7_without_panicking() {
        assert!(parse_plain_http_uri("abcdef\u{00e9}").is_err());
    }

    #[test]
    fn basic_auth_rejects_trailing_tokens_after_credentials() {
        // Made at run time: a literal here reads as a shipped credential to scanners.
        let auth = PortAuth {
            username: "alice".into(),
            password: format!("pw-{}", std::process::id()),
        };
        let token = crate::upstream::basic_token(&auth.username, &auth.password);
        let ok = vec![format!("Proxy-Authorization: Basic {token}")];
        assert!(authorized(&ok, &auth));
        let trailing = vec![format!("Proxy-Authorization: Basic {token} extra")];
        assert!(!authorized(&trailing, &auth));
    }

    #[tokio::test]
    async fn request_rejects_tab_and_non_graphic_bytes_in_raw_target() {
        use tokio::io::{AsyncWriteExt, BufReader};
        use tokio::net::{TcpListener, TcpStream};

        async fn parse_raw(raw: &[u8]) -> super::Result<super::Request> {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let mut client = TcpStream::connect(listener.local_addr().unwrap())
                .await
                .unwrap();
            let (server, _) = listener.accept().await.unwrap();
            client.write_all(raw).await.unwrap();
            drop(client);
            let mut reader = BufReader::new(server);
            super::request(&mut reader, None).await
        }

        for bad in [
            b"GET http://example.com/a\tb HTTP/1.1\r\nHost: example.com\r\n\r\n".as_slice(),
            b"CONNECT example.com\t:443 HTTP/1.1\r\nHost: example.com:443\r\n\r\n".as_slice(),
            b"GET http://example.com/\xc3\xa9 HTTP/1.1\r\nHost: example.com\r\n\r\n".as_slice(),
            b"GET  HTTP/1.1\r\nHost: example.com\r\n\r\n".as_slice(),
        ] {
            assert!(
                parse_raw(bad).await.is_err(),
                "expected rejection for {bad:?}"
            );
        }

        // Tabs remain valid inside ordinary header values when request-target is clean.
        let ok = parse_raw(
            b"GET http://example.com/ok?a=1 HTTP/1.1\r\nHost: example.com\r\nX-Note: a\tb\r\n\r\n",
        )
        .await
        .unwrap();
        assert_eq!(ok.target.host, "example.com");
        assert_eq!(ok.target.port, 80);
    }
}
