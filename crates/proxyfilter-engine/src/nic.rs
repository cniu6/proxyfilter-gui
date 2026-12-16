//! Source and outbound-interface selection for sockets owned by this process.
use anyhow::Result;
use proxyfilter_core::NetworkInterfaceInfo;
use std::net::SocketAddr;
use tokio::net::{TcpSocket, UdpSocket};

#[cfg(unix)]
mod unix_nic;
#[cfg(windows)]
mod windows_nic;

/// List actual adapters, returning an empty list rather than sample data when unavailable.
pub fn list_system_interfaces() -> Vec<NetworkInterfaceInfo> {
    try_list_system_interfaces().unwrap_or_default()
}

/// List actual adapters, distinguishing OS errors and unsupported platforms from an empty list.
pub fn try_list_system_interfaces() -> Result<Vec<NetworkInterfaceInfo>> {
    #[cfg(windows)]
    {
        Ok(windows_nic::adapters()?
            .into_iter()
            .map(|nic| nic.info)
            .collect())
    }
    #[cfg(unix)]
    {
        unix_nic::adapters()
    }
    #[cfg(not(any(windows, unix)))]
    Err(unavailable())
}

#[cfg(not(any(windows, unix)))]
fn unavailable() -> anyhow::Error {
    std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "本平台尚未实现网卡枚举与绑定",
    )
    .into()
}

/// Bind a new TCP socket to a current interface ID before connecting. Discard the
/// socket on any error. This does not alter the system routing table or other sockets.
pub async fn bind_tcp_interface(socket: &TcpSocket, target: SocketAddr, id: &str) -> Result<()> {
    #[cfg(windows)]
    {
        let binding = windows_nic::select(target, id).await?;
        binding.pin(socket)?;
        socket.bind(binding.source)?;
        Ok(())
    }
    #[cfg(unix)]
    {
        let binding = unix_nic::select(target, id).await?;
        binding.pin(socket)?;
        socket.bind(binding.source)?;
        Ok(())
    }
    #[cfg(not(any(windows, unix)))]
    {
        let _ = (socket, target, id);
        Err(unavailable())
    }
}

/// Create a UDP socket bound to the selected interface for this target. The
/// caller connects it to the checked peer. No wildcard or default-route retry.
pub async fn bind_udp_interface(target: SocketAddr, id: &str) -> Result<UdpSocket> {
    #[cfg(windows)]
    {
        let binding = windows_nic::select(target, id).await?;
        let socket = UdpSocket::bind(binding.source).await?;
        binding.pin(&socket)?;
        Ok(socket)
    }
    #[cfg(unix)]
    {
        let binding = unix_nic::select(target, id).await?;
        let socket = UdpSocket::bind(binding.source).await?;
        binding.pin(&socket)?;
        Ok(socket)
    }
    #[cfg(not(any(windows, unix)))]
    {
        let _ = (target, id);
        Err(unavailable())
    }
}

#[cfg(test)]
mod tests;
