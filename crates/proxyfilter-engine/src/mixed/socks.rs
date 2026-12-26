//! SOCKS5 and SOCKS4/4a negotiation. Exact frame reads leave pipelined data in
//! the socket.

use super::protocol::same_secret;
use super::{Command, Endpoint, Request};
use anyhow::{bail, ensure, Result};
use proxyfilter_core::PortAuth;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

pub(super) async fn request(stream: &mut TcpStream, auth: Option<&PortAuth>) -> Result<Request> {
    ensure!(stream.read_u8().await? == 5, "invalid SOCKS version");
    let mut methods = vec![0; stream.read_u8().await? as usize];
    stream.read_exact(&mut methods).await?;
    // 0 is "no authentication", 2 is user name and password (RFC 1929).
    let method = if auth.is_some() { 2 } else { 0 };
    if !methods.contains(&method) {
        stream.write_all(&[5, 0xff]).await?;
        bail!("client did not offer the SOCKS5 method this port requires");
    }
    stream.write_all(&[5, method]).await?;
    if let Some(auth) = auth {
        authenticate(stream, auth).await?;
    }
    let mut head = [0; 4];
    stream.read_exact(&mut head).await?;
    let mut failure = 1;
    let result = async {
        ensure!(head[0] == 5 && head[2] == 0, "invalid SOCKS5 request");
        let command = match head[1] {
            1 => Command::SocksConnect,
            3 => Command::UdpAssociate,
            _ => {
                failure = 7;
                bail!("unsupported SOCKS5 command");
            }
        };
        failure = 8;
        let (host, port) = read_address(stream, head[3]).await?;
        let target = Endpoint::new(&host, port)?;
        ensure!(
            port != 0 || command == Command::UdpAssociate,
            "missing destination port"
        );
        Ok(Request {
            command,
            target,
            initial_payload: Vec::new(),
        })
    }
    .await;
    if result.is_err() {
        reply(stream, failure, None).await?;
    }
    result
}

async fn authenticate(stream: &mut TcpStream, auth: &PortAuth) -> Result<()> {
    ensure!(
        stream.read_u8().await? == 1,
        "invalid SOCKS5 password request"
    );
    let mut name = vec![0; stream.read_u8().await? as usize];
    stream.read_exact(&mut name).await?;
    let mut password = vec![0; stream.read_u8().await? as usize];
    stream.read_exact(&mut password).await?;
    // Check both before answering so timing does not single out the user name.
    let ok = same_secret(&name, auth.username.as_bytes())
        & same_secret(&password, auth.password.as_bytes());
    stream.write_all(&[1, u8::from(!ok)]).await?;
    ensure!(ok, "wrong SOCKS5 user name or password");
    Ok(())
}

/// SOCKS4 and 4a carry no password, so a port that requires one refuses them.
pub(super) async fn request_v4(stream: &mut TcpStream, auth: Option<&PortAuth>) -> Result<Request> {
    ensure!(stream.read_u8().await? == 4, "invalid SOCKS version");
    let command = stream.read_u8().await?;
    let port = stream.read_u16().await?;
    let ip = Ipv4Addr::from(stream.read_u32().await?);
    let _user = read_text(stream).await?;
    let result = async {
        // 4a: an address of 0.0.0.x with x != 0 announces a domain after the user id.
        let host = match ip.octets() {
            [0, 0, 0, x] if x != 0 => String::from_utf8(read_text(stream).await?)?,
            _ => ip.to_string(),
        };
        ensure!(
            auth.is_none(),
            "this port requires a password, which SOCKS4 cannot send"
        );
        ensure!(command == 1, "unsupported SOCKS4 command");
        ensure!(port != 0, "missing destination port");
        Ok(Request {
            command: Command::Socks4Connect,
            target: Endpoint::new(&host, port)?,
            initial_payload: Vec::new(),
        })
    }
    .await;
    if result.is_err() {
        reply_v4(stream, false).await?;
    }
    result
}

/// A NUL-terminated SOCKS4 field of at most 255 bytes.
async fn read_text(stream: &mut TcpStream) -> Result<Vec<u8>> {
    let mut text = Vec::new();
    loop {
        match stream.read_u8().await? {
            0 => return Ok(text),
            byte => text.push(byte),
        }
        ensure!(text.len() <= 255, "SOCKS4 field too long");
    }
}

pub(super) async fn reply_v4(stream: &mut TcpStream, granted: bool) -> Result<()> {
    let code = if granted { 90 } else { 91 };
    stream.write_all(&[0, code, 0, 0, 0, 0, 0, 0]).await?;
    Ok(())
}

async fn read_address(stream: &mut TcpStream, atyp: u8) -> Result<(String, u16)> {
    let host = match atyp {
        1 => Ipv4Addr::from(stream.read_u32().await?).to_string(),
        4 => Ipv6Addr::from(stream.read_u128().await?).to_string(),
        3 => {
            let len = stream.read_u8().await?;
            ensure!(len > 0, "empty SOCKS5 domain");
            let mut domain = vec![0; len as usize];
            stream.read_exact(&mut domain).await?;
            String::from_utf8(domain)?
        }
        _ => bail!("invalid SOCKS5 address type"),
    };
    Ok((host, stream.read_u16().await?))
}

fn append_ip(frame: &mut Vec<u8>, ip: IpAddr) {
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
}

pub(super) async fn reply(
    stream: &mut TcpStream,
    code: u8,
    bound: Option<SocketAddr>,
) -> Result<()> {
    let mut frame = vec![5, code, 0];
    let addr = bound.unwrap_or_else(|| SocketAddr::from(([0; 4], 0)));
    append_ip(&mut frame, addr.ip());
    frame.extend_from_slice(&addr.port().to_be_bytes());
    stream.write_all(&frame).await?;
    Ok(())
}
