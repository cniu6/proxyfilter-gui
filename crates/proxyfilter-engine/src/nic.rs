//! Source and outbound-interface selection for sockets owned by this process.
use anyhow::Result;
use proxyfilter_core::{nic_members, nic_strategy, NetworkInterfaceInfo, NicMissingPolicy};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
#[cfg(not(target_arch = "wasm32"))]
use tokio::net::{TcpSocket, UdpSocket};

/// The selected adapter is missing or disconnected (eligible for `FallbackDirect`).
#[derive(Debug)]
pub(crate) struct NicMissingOrOffline(pub &'static str);

impl std::fmt::Display for NicMissingOrOffline {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0)
    }
}

impl std::error::Error for NicMissingOrOffline {}

/// The selected adapter is UP, but does not carry a compatible address for this
/// target's IP family/scope (callers resolving dual-stack names should try another
/// address instead of failing open onto a different interface).
#[derive(Debug)]
pub struct NicFamilyMismatch(pub &'static str);

impl std::fmt::Display for NicFamilyMismatch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0)
    }
}

impl std::error::Error for NicFamilyMismatch {}

/// Whether an adapter carries at least one address that represents a real
/// assigned identity (excluding unspecified, multicast, and link-local-only
/// APIPA/SLAAC leftovers after DHCP loss). Loopback counts so loopback adapters
/// still report `NicFamilyMismatch` for non-loopback targets.
#[cfg(any(windows, unix, test))]
pub(super) fn has_non_link_local_addr(ipv4: &[String], ipv6: &[String]) -> bool {
    ipv4.iter()
        .chain(ipv6)
        .filter_map(|s| s.parse::<IpAddr>().ok())
        .any(|addr| match addr.to_canonical() {
            IpAddr::V4(v4) => !v4.is_unspecified() && !v4.is_multicast() && !v4.is_link_local(),
            IpAddr::V6(v6) => {
                !v6.is_unspecified() && !v6.is_multicast() && !v6.is_unicast_link_local()
            }
        })
}

/// Distinguish an UP adapter that lost all usable IP addresses (eligible for
/// `NicMissingPolicy::FallbackDirect`) from one that carries usable addresses
/// only in another family or scope (must stay `NicFamilyMismatch`).
#[cfg(any(windows, unix, test))]
pub(super) fn missing_source_error(has_any_usable_addr: bool) -> anyhow::Error {
    if has_any_usable_addr {
        NicFamilyMismatch("指定网卡无匹配的首选源地址").into()
    } else {
        NicMissingOrOffline("指定网卡暂无可用 IP 地址").into()
    }
}

#[cfg(not(target_arch = "wasm32"))]
mod sets;
#[cfg(unix)]
mod unix_nic;
#[cfg(windows)]
mod windows_nic;
#[cfg(not(target_arch = "wasm32"))]
use sets::attempts;
#[cfg(not(target_arch = "wasm32"))]
pub use sets::{connect_tcp_interface, MEMBER_TIMEOUT};
#[cfg(unix)]
use unix_nic as platform;
#[cfg(windows)]
use windows_nic as platform;

/// The first member that can carry `target`. A family mismatch wins over a
/// missing adapter so callers go on to the next resolved address.
#[cfg(any(windows, unix))]
async fn select(target: SocketAddr, id: &str) -> Result<platform::Binding> {
    let (mut mismatch, mut last) = (None, None);
    for member in attempts(id) {
        match platform::select(target, member).await {
            Ok(binding) => return Ok(binding),
            Err(err) if err.is::<NicFamilyMismatch>() => mismatch = Some(err),
            Err(err) => last = Some(err),
        }
    }
    Err(mismatch
        .or(last)
        .unwrap_or_else(|| NicMissingOrOffline("未选择出站网卡").into()))
}

/// The one adapter a flow with several sockets (a proxy control connection and
/// its UDP relay socket) should use, so both leave the same way. A single id,
/// or a set with no usable member, comes back unchanged.
pub async fn resolve_interface(target: SocketAddr, id: &str) -> String {
    #[cfg(any(windows, unix))]
    if nic_strategy(id).is_some() {
        for member in attempts(id) {
            if platform::select(target, member).await.is_ok() {
                return member.to_owned();
            }
        }
    }
    let _ = target;
    id.to_owned()
}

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

#[cfg(not(target_arch = "wasm32"))]
/// Bind a new TCP socket to a current interface ID before connecting. Discard the
/// socket on any error. This does not alter the system routing table or other sockets.
pub async fn bind_tcp_interface(socket: &TcpSocket, target: SocketAddr, id: &str) -> Result<()> {
    #[cfg(any(windows, unix))]
    {
        let binding = select(target, id).await?;
        socket.bind(binding.source)?;
        binding.pin(socket)?;
        Ok(())
    }
    #[cfg(not(any(windows, unix)))]
    {
        let _ = (socket, target, id);
        Err(unavailable())
    }
}

#[cfg(not(target_arch = "wasm32"))]
/// Create a UDP socket bound to the selected interface for this target. The
/// caller connects it to the checked peer. No wildcard or default-route retry.
pub async fn bind_udp_interface(target: SocketAddr, id: &str) -> Result<UdpSocket> {
    #[cfg(any(windows, unix))]
    {
        let binding = select(target, id).await?;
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

/// Whether `id` is a Windows adapter GUID (`{8-4-4-4-12}`) seen on Linux or
/// macOS, where no adapter can ever carry it. Profiles imported from Windows
/// (for example a Proxifier PPX) bring such ids; failing closed on them would
/// block every matching flow on this machine for good. On Windows every id
/// is a GUID, so nothing is foreign there and missing adapters keep the
/// rule's own policy.
pub fn is_foreign_adapter_id(id: &str) -> bool {
    let members = nic_members(id);
    !members.is_empty() && members.into_iter().all(is_foreign_member)
}

fn is_foreign_member(id: &str) -> bool {
    let guid = {
        let inner = id
            .trim()
            .strip_prefix('{')
            .and_then(|s| s.strip_suffix('}'));
        inner.is_some_and(|s| {
            let parts: Vec<&str> = s.split('-').collect();
            parts.len() == 5
                && parts
                    .iter()
                    .zip([8, 4, 4, 4, 12])
                    .all(|(p, n)| p.len() == n && p.chars().all(|c| c.is_ascii_hexdigit()))
        })
    };
    !cfg!(windows) && guid
}

/// Missing adapters fall back to direct under `FallbackDirect`, and always
/// when the id belongs to another operating system.
fn may_fall_back(id: &str, policy: NicMissingPolicy, err: &anyhow::Error) -> bool {
    err.is::<NicMissingOrOffline>()
        && (policy == NicMissingPolicy::FallbackDirect || is_foreign_adapter_id(id))
}

#[cfg(not(target_arch = "wasm32"))]
/// Bind a new TCP socket to `id`, honoring `policy` if the adapter is missing or offline.
/// Returns `Ok(true)` when pinned to `id`, or `Ok(false)` when falling back to system default egress.
pub async fn bind_tcp_interface_or_fallback(
    socket: &TcpSocket,
    target: SocketAddr,
    id: &str,
    policy: NicMissingPolicy,
) -> Result<bool> {
    match bind_tcp_interface(socket, target, id).await {
        Ok(()) => Ok(true),
        Err(err) if may_fall_back(id, policy, &err) => Ok(false),
        Err(err) => Err(err),
    }
}

#[cfg(not(target_arch = "wasm32"))]
/// Create a UDP socket bound to `id`, honoring `policy` if the adapter is missing or offline.
/// Returns `(socket, true)` when pinned to `id`, or `(default_socket, false)` on default fallback.
pub async fn bind_udp_interface_or_fallback(
    target: SocketAddr,
    id: &str,
    policy: NicMissingPolicy,
) -> Result<(UdpSocket, bool)> {
    match bind_udp_interface(target, id).await {
        Ok(sock) => Ok((sock, true)),
        Err(err) if may_fall_back(id, policy, &err) => {
            let local = match target {
                SocketAddr::V4(_) => IpAddr::V4(Ipv4Addr::UNSPECIFIED),
                SocketAddr::V6(_) => IpAddr::V6(Ipv6Addr::UNSPECIFIED),
            };
            Ok((UdpSocket::bind((local, 0)).await?, false))
        }
        Err(err) => Err(err),
    }
}

/// Pin a socket that is already bound to the interface `id`, unless the
/// policy lets it go the default way when the interface is gone.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) async fn pin_interface(
    target: SocketAddr,
    id: &str,
    policy: NicMissingPolicy,
    socket: &UdpSocket,
) -> Result<()> {
    #[cfg(any(windows, unix))]
    {
        let pinned = match select(target, id).await {
            Ok(binding) => binding.pin(socket),
            Err(err) => Err(err),
        };
        match pinned {
            Err(err) if !matches!(policy, NicMissingPolicy::Block) => {
                tracing::debug!(%err, "Cannot pin the socket to the interface");
                Ok(())
            }
            other => other,
        }
    }
    #[cfg(not(any(windows, unix)))]
    {
        let _ = (target, id, policy, socket);
        Err(unavailable().into())
    }
}

#[cfg(test)]
mod tests;
