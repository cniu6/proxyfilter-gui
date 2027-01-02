use super::{NicFamilyMismatch, NicMissingOrOffline};
use anyhow::{bail, ensure, Context, Result};
use proxyfilter_core::NetworkInterfaceInfo;
use std::ffi::CStr;
use std::mem::{align_of, size_of};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::os::windows::io::AsRawSocket;
use windows::Win32::Foundation::{ERROR_BUFFER_OVERFLOW, ERROR_NO_DATA, ERROR_SUCCESS};
use windows::Win32::NetworkManagement::IpHelper::{
    GetAdaptersAddresses, GetIfEntry2, GAA_FLAG_INCLUDE_GATEWAYS, IP_ADAPTER_ADDRESSES_LH,
    MIB_IF_ROW2,
};
use windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;
use windows::Win32::Networking::WinSock::{
    setsockopt, IpDadStatePreferred, WSAGetLastError, AF_INET, AF_INET6, AF_UNSPEC, IPPROTO_IP,
    IPPROTO_IPV6, IPV6_UNICAST_IF, IP_UNICAST_IF, SOCKADDR_IN, SOCKADDR_IN6, SOCKET,
    SOCKET_ADDRESS, SOCKET_ERROR,
};

pub(super) struct Adapter {
    pub info: NetworkInterfaceInfo,
    v6_index: u32,
}

pub(super) struct Binding {
    pub source: SocketAddr,
    index: u32,
}

impl Binding {
    pub fn pin(&self, socket: &impl AsRawSocket) -> Result<()> {
        // Winsock's IPv4 option takes a DWORD in network byte order; IPv6 uses host order.
        let (level, option, index) = if self.source.is_ipv4() {
            (IPPROTO_IP.0, IP_UNICAST_IF, self.index.to_be_bytes())
        } else {
            (IPPROTO_IPV6.0, IPV6_UNICAST_IF, self.index.to_ne_bytes())
        };
        let handle = SOCKET(socket.as_raw_socket() as usize);
        if unsafe { setsockopt(handle, level, option, Some(&index)) } == SOCKET_ERROR {
            let code = unsafe { WSAGetLastError().0 };
            return Err(std::io::Error::from_raw_os_error(code)).context("无法绑定指定的单播接口");
        }
        Ok(())
    }
}

pub(super) async fn select(target: SocketAddr, id: &str) -> Result<Binding> {
    ensure!(!id.is_empty(), "未选择出站网卡");
    let id = id.to_owned();
    tokio::task::spawn_blocking(move || {
        // Adapter indices are reusable across reboots. Always translate the persistent ID
        // against a fresh snapshot, not a friendly name or previously displayed index.
        let nic = adapters()?
            .into_iter()
            .find(|n| n.info.id.eq_ignore_ascii_case(&id))
            .ok_or(NicMissingOrOffline("找不到指定网卡，请重新选择"))?;
        nic.binding(target)
    })
    .await?
}

impl Adapter {
    fn binding(&self, target: SocketAddr) -> Result<Binding> {
        let ip = target.ip();
        if !self.info.is_up {
            return Err(NicMissingOrOffline("指定网卡未连接").into());
        }
        ensure!(
            !ip.is_unspecified() && !ip.is_multicast() && ip == ip.to_canonical(),
            "目标不是受支持的单播地址"
        );
        let (addresses, index) = match target {
            SocketAddr::V4(addr) => {
                ensure!(!addr.ip().is_broadcast(), "不支持广播地址");
                (&self.info.ipv4, self.info.if_index)
            }
            SocketAddr::V6(addr) => {
                ensure!(
                    addr.scope_id() == 0 || addr.scope_id() == self.v6_index,
                    "目标区域与网卡不匹配"
                );
                (&self.info.ipv6, self.v6_index)
            }
        };
        if index == 0 {
            return Err(NicFamilyMismatch("指定网卡不支持目标地址族").into());
        }
        let has_any_usable_addr = super::has_non_link_local_addr(&self.info.ipv4, &self.info.ipv6);
        let local = addresses
            .iter()
            .filter_map(|s| s.parse::<IpAddr>().ok())
            .find(|addr| {
                !addr.is_unspecified()
                    && !addr.is_multicast()
                    && addr.is_loopback() == ip.is_loopback()
                    && match (*addr, ip) {
                        (IpAddr::V4(a), IpAddr::V4(b)) => a.is_link_local() == b.is_link_local(),
                        (IpAddr::V6(a), IpAddr::V6(b)) => {
                            a.is_unicast_link_local() == b.is_unicast_link_local()
                        }
                        _ => false,
                    }
            })
            .ok_or_else(|| super::missing_source_error(has_any_usable_addr))?;
        let mut source = SocketAddr::new(local, 0);
        if let SocketAddr::V6(v6) = &mut source {
            if v6.ip().is_unicast_link_local() {
                v6.set_scope_id(index);
            }
        }
        Ok(Binding { source, index })
    }
}

pub(super) fn adapters() -> Result<Vec<Adapter>> {
    // The API writes a linked list and sockaddr values into one caller-owned,
    // aligned buffer. Traverse all pointers before releasing or resizing it.
    const {
        assert!(align_of::<u64>() >= align_of::<IP_ADAPTER_ADDRESSES_LH>());
    }
    let mut bytes = 32 * 1024u32;
    let mut storage = Vec::<u64>::new();
    for _ in 0..4 {
        ensure!((1..=16 * 1024 * 1024).contains(&bytes), "网卡信息长度异常");
        storage.resize((bytes as usize).div_ceil(size_of::<u64>()), 0);
        let mut cursor = storage.as_mut_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
        let result = unsafe {
            GetAdaptersAddresses(
                AF_UNSPEC.0.into(),
                GAA_FLAG_INCLUDE_GATEWAYS,
                None,
                Some(cursor),
                &mut bytes,
            )
        };
        if result == ERROR_BUFFER_OVERFLOW.0 {
            continue;
        }
        if result == ERROR_NO_DATA.0 {
            return Ok(vec![]);
        }
        ensure!(
            result == ERROR_SUCCESS.0,
            "GetAdaptersAddresses failed ({result})"
        );
        let mut entries = Vec::new();
        while let Some(nic) = unsafe { cursor.as_ref() } {
            if let Some(info) = unsafe { describe(nic) } {
                entries.push(info);
            }
            cursor = nic.Next;
        }
        return Ok(entries);
    }
    bail!("网卡列表持续变化，请重试")
}

// SAFETY: the caller owns the Windows adapter buffer and all referenced addresses.
unsafe fn address(data: &SOCKET_ADDRESS) -> Option<IpAddr> {
    let ptr = data.lpSockaddr;
    let size = usize::try_from(data.iSockaddrLength).ok()?;
    if ptr.is_null() || size < size_of::<u16>() {
        return None;
    }
    match unsafe { (*ptr).sa_family } {
        AF_INET if size >= size_of::<SOCKADDR_IN>() => {
            let bytes = unsafe { (*ptr.cast::<SOCKADDR_IN>()).sin_addr.S_un.S_addr }.to_ne_bytes();
            Some(Ipv4Addr::from(bytes).into())
        }
        AF_INET6 if size >= size_of::<SOCKADDR_IN6>() => {
            let bytes = unsafe { (*ptr.cast::<SOCKADDR_IN6>()).sin6_addr.u.Byte };
            Some(Ipv6Addr::from(bytes).into())
        }
        _ => None,
    }
}

// SAFETY: all pointers must refer to a live GetAdaptersAddresses buffer.
unsafe fn describe(nic: &IP_ADAPTER_ADDRESSES_LH) -> Option<Adapter> {
    if nic.AdapterName.is_null() {
        return None;
    }
    let name = unsafe { CStr::from_ptr(nic.AdapterName.0.cast()) }
        .to_str()
        .ok()?
        .to_owned();
    if name.is_empty() {
        return None;
    }
    let friendly_name = if nic.FriendlyName.is_null() {
        name.clone()
    } else {
        unsafe { nic.FriendlyName.to_string() }.unwrap_or_else(|_| name.clone())
    };
    let mut ipv4 = Vec::new();
    let mut ipv6 = Vec::new();
    let mut ptr = nic.FirstUnicastAddress;
    while let Some(unicast) = unsafe { ptr.as_ref() } {
        if unicast.DadState == IpDadStatePreferred {
            match unsafe { address(&unicast.Address) } {
                Some(IpAddr::V4(ip)) => ipv4.push(ip.to_string()),
                Some(IpAddr::V6(ip)) => ipv6.push(ip.to_string()),
                None => (),
            }
        }
        ptr = unicast.Next;
    }
    let gateway = unsafe { nic.FirstGatewayAddress.as_ref() }
        .and_then(|g| unsafe { address(&g.Address) })
        .map(|ip| ip.to_string());
    let mac = (nic.PhysicalAddressLength == 6).then(|| {
        nic.PhysicalAddress[..6]
            .iter()
            .map(|b| format!("{b:02X}"))
            .collect::<Vec<_>>()
            .join(":")
    });
    // HardwareInterface is bit zero. Virtual adapters can also have type Ethernet.
    let mut row = MIB_IF_ROW2 {
        InterfaceLuid: nic.Luid,
        ..Default::default()
    };
    let is_physical = unsafe { GetIfEntry2(&mut row) } == ERROR_SUCCESS
        && row.InterfaceAndOperStatusFlags._bitfield & 1 != 0;
    let speed_mbps = match nic.TransmitLinkSpeed {
        u64::MAX => 0,
        speed => speed / 1_000_000,
    };
    Some(Adapter {
        info: NetworkInterfaceInfo {
            id: name.clone(),
            luid: unsafe { nic.Luid.Value },
            if_index: unsafe { nic.Anonymous1.Anonymous.IfIndex },
            name,
            friendly_name,
            ipv4,
            ipv6,
            gateway,
            mac,
            speed_mbps,
            is_up: nic.OperStatus == IfOperStatusUp,
            is_physical,
        },
        v6_index: nic.Ipv6IfIndex,
    })
}
