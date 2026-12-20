//! SOCKS4 / SOCKS4a client (`CONNECT` only). A literal IPv4 target uses the
//! plain SOCKS4 form; a name uses SOCKS4a so the proxy resolves it. SOCKS4 has
//! no IPv6 addressing.

use anyhow::{bail, ensure, Result};
use std::net::{IpAddr, Ipv4Addr};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

/// Build the request. `user_id` is the node's user name (empty when none).
pub(crate) fn request(user_id: &str, host: &str, port: u16) -> Result<Vec<u8>> {
    ensure!(
        !user_id.as_bytes().contains(&0),
        "SOCKS4 user id contains NUL"
    );
    let mut frame = vec![4, 1];
    frame.extend_from_slice(&port.to_be_bytes());
    let name = match host.parse::<IpAddr>() {
        Ok(IpAddr::V4(ip)) => {
            frame.extend_from_slice(&ip.octets());
            None
        }
        Ok(IpAddr::V6(_)) => bail!("SOCKS4 cannot address an IPv6 target"),
        Err(_) => {
            ensure!(
                !host.is_empty() && !host.as_bytes().contains(&0),
                "invalid SOCKS4a target"
            );
            // 0.0.0.x with x != 0 announces a name after the user id.
            frame.extend_from_slice(&Ipv4Addr::new(0, 0, 0, 1).octets());
            Some(host)
        }
    };
    frame.extend_from_slice(user_id.as_bytes());
    frame.push(0);
    if let Some(name) = name {
        frame.extend_from_slice(name.as_bytes());
        frame.push(0);
    }
    Ok(frame)
}

/// Tunnel to `host:port` through the SOCKS4/4a proxy on `stream`.
pub async fn connect<S>(stream: &mut S, user_id: &str, host: &str, port: u16) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    stream.write_all(&request(user_id, host, port)?).await?;
    stream.flush().await?;
    let mut reply = [0u8; 8];
    stream.read_exact(&mut reply).await?;
    ensure!(reply[0] == 0, "invalid SOCKS4 reply");
    match reply[1] {
        0x5a => Ok(()),
        0x5b => bail!("SOCKS4 upstream rejected or failed the request"),
        0x5c | 0x5d => bail!("SOCKS4 upstream rejected the user id"),
        other => bail!("unexpected SOCKS4 reply code ({other})"),
    }
}
