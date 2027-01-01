//! SOCKS5 client: no-auth and username/password (RFC 1929), `CONNECT` and
//! `UDP ASSOCIATE`.

use super::Credentials;
use anyhow::{bail, ensure, Result};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

/// `CONNECT` command byte.
pub const CONNECT: u8 = 1;
/// `UDP ASSOCIATE` command byte.
pub const UDP_ASSOCIATE: u8 = 3;

/// Append `ATYP ADDR` for `host` (a literal IP or a domain name kept as a name
/// so the proxy resolves it).
fn push_address(frame: &mut Vec<u8>, host: &str) -> Result<()> {
    let host = host
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(host);
    if let Ok(ip) = host.parse::<IpAddr>() {
        match ip.to_canonical() {
            IpAddr::V4(v4) => {
                frame.push(1);
                frame.extend_from_slice(&v4.octets());
            }
            IpAddr::V6(v6) => {
                frame.push(4);
                frame.extend_from_slice(&v6.octets());
            }
        }
    } else {
        ensure!(!host.is_empty(), "empty SOCKS5 target");
        frame.extend_from_slice(&[3, u8::try_from(host.len())?]);
        frame.extend_from_slice(host.as_bytes());
    }
    Ok(())
}

async fn read_address<S>(stream: &mut S, atyp: u8) -> Result<(String, u16)>
where
    S: AsyncRead + Unpin,
{
    let host = match atyp {
        1 => Ipv4Addr::from(stream.read_u32().await?).to_string(),
        4 => IpAddr::V6(Ipv6Addr::from(stream.read_u128().await?))
            .to_canonical()
            .to_string(),
        3 => {
            let len = stream.read_u8().await?;
            ensure!(len > 0, "empty SOCKS5 domain");
            let mut name = vec![0; usize::from(len)];
            stream.read_exact(&mut name).await?;
            String::from_utf8(name)?
        }
        _ => bail!("invalid SOCKS5 address type"),
    };
    Ok((host, stream.read_u16().await?))
}

/// RFC 1929 sub-negotiation.
async fn authenticate<S>(stream: &mut S, auth: Credentials<'_>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let user = auth.username.as_bytes();
    let pass = auth.password.as_bytes();
    ensure!(
        (1..=255).contains(&user.len()) && pass.len() <= 255,
        "SOCKS5 credentials too long"
    );
    let mut frame = Vec::with_capacity(3 + user.len() + pass.len());
    frame.extend_from_slice(&[1, u8::try_from(user.len())?]);
    frame.extend_from_slice(user);
    frame.push(u8::try_from(pass.len())?);
    frame.extend_from_slice(pass);
    stream.write_all(&frame).await?;
    stream.flush().await?;
    let mut reply = [0u8; 2];
    stream.read_exact(&mut reply).await?;
    ensure!(reply[0] == 1, "invalid SOCKS5 authentication reply");
    ensure!(reply[1] == 0, "SOCKS5 upstream rejected the credentials");
    Ok(())
}

/// Complete a `CONNECT` or `UDP ASSOCIATE` with a SOCKS5 upstream and return
/// the `BND.ADDR`/`BND.PORT` it reported. The greeting offers no-auth, and
/// also username/password when `auth` is set; credentials are only sent when
/// the server selects that method.
pub async fn request<S>(
    stream: &mut S,
    auth: Option<Credentials<'_>>,
    command: u8,
    host: &str,
    port: u16,
) -> Result<(String, u16)>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let mut frame = vec![5, command, 0];
    push_address(&mut frame, host)?;
    frame.extend_from_slice(&port.to_be_bytes());
    let greeting: &[u8] = if auth.is_some() {
        &[5, 2, 0, 2]
    } else {
        &[5, 1, 0]
    };
    stream.write_all(greeting).await?;
    stream.flush().await?;
    let mut method = [0u8; 2];
    stream.read_exact(&mut method).await?;
    ensure!(method[0] == 5, "invalid SOCKS5 method reply");
    match (method[1], auth) {
        (0, _) => {}
        (2, Some(auth)) => authenticate(stream, auth).await?,
        (0xff, _) => bail!("SOCKS5 upstream accepts none of the offered authentication methods"),
        _ => bail!("SOCKS5 upstream selected an unsupported authentication method"),
    }
    stream.write_all(&frame).await?;
    stream.flush().await?;
    let mut head = [0u8; 4];
    stream.read_exact(&mut head).await?;
    ensure!(head[0] == 5 && head[2] == 0, "invalid SOCKS5 reply");
    ensure!(
        head[1] == 0,
        "SOCKS5 upstream refused the request ({})",
        head[1]
    );
    read_address(stream, head[3]).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn push_address_strips_brackets_and_canonicalizes_ipv4_mapped() {
        let mut frame = Vec::new();
        push_address(&mut frame, "192.0.2.1").unwrap();
        assert_eq!(frame, [1, 192, 0, 2, 1]);

        frame.clear();
        push_address(&mut frame, "::ffff:192.0.2.1").unwrap();
        assert_eq!(frame, [1, 192, 0, 2, 1]);

        frame.clear();
        push_address(&mut frame, "[::ffff:192.0.2.1]").unwrap();
        assert_eq!(frame, [1, 192, 0, 2, 1]);

        let v6: Ipv6Addr = "2001:db8::1".parse().unwrap();
        frame.clear();
        push_address(&mut frame, "[2001:db8::1]").unwrap();
        assert_eq!(frame[0], 4);
        assert_eq!(&frame[1..], &v6.octets());

        frame.clear();
        push_address(&mut frame, "example.test").unwrap();
        assert_eq!(&frame[..2], &[3, 12]);
        assert_eq!(&frame[2..], b"example.test");

        assert!(push_address(&mut frame, "").is_err());
        assert!(push_address(&mut frame, "[]").is_err());
    }

    #[tokio::test]
    async fn read_address_canonicalizes_ipv4_mapped_v6() {
        let mapped = Ipv4Addr::new(192, 0, 2, 1).to_ipv6_mapped();
        let mut bytes = Vec::with_capacity(18);
        bytes.extend_from_slice(&mapped.octets());
        bytes.extend_from_slice(&53u16.to_be_bytes());
        let mut cursor = Cursor::new(bytes);
        let (host, port) = read_address(&mut cursor, 4).await.unwrap();
        assert_eq!((host.as_str(), port), ("192.0.2.1", 53));
    }
}
