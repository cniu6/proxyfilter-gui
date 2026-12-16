//! SOCKS5 no-auth negotiation. Exact frame reads leave pipelined data in the socket.

use super::{Command, Endpoint, Request};
use anyhow::{bail, ensure, Result};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

pub(super) async fn request(stream: &mut TcpStream) -> Result<Request> {
    ensure!(stream.read_u8().await? == 5, "invalid SOCKS version");
    let mut methods = vec![0; stream.read_u8().await? as usize];
    stream.read_exact(&mut methods).await?;
    if !methods.contains(&0) {
        stream.write_all(&[5, 0xff]).await?;
        bail!("client did not offer SOCKS5 no-auth");
    }
    stream.write_all(&[5, 0]).await?;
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
    match ip {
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

/// Exchange a complete CONNECT or UDP ASSOCIATE with a no-auth SOCKS5 upstream.
pub(crate) async fn upstream(
    stream: &mut TcpStream,
    cmd: u8,
    host: &str,
    port: u16,
) -> Result<(String, u16)> {
    let mut frame = vec![5, cmd, 0];
    if let Ok(ip) = host.parse::<IpAddr>() {
        append_ip(&mut frame, ip);
    } else {
        ensure!(!host.is_empty(), "empty SOCKS5 target");
        frame.extend_from_slice(&[3, u8::try_from(host.len())?]);
        frame.extend_from_slice(host.as_bytes());
    }
    frame.extend_from_slice(&port.to_be_bytes());
    stream.write_all(&[5, 1, 0]).await?;
    let mut method = [0; 2];
    stream.read_exact(&mut method).await?;
    ensure!(method == [5, 0], "SOCKS5 upstream rejected no-auth");
    stream.write_all(&frame).await?;
    let mut head = [0; 4];
    stream.read_exact(&mut head).await?;
    ensure!(head[0] == 5 && head[2] == 0, "invalid SOCKS5 reply");
    ensure!(
        head[1] == 0,
        "SOCKS5 upstream refused request ({})",
        head[1]
    );
    read_address(stream, head[3]).await
}
