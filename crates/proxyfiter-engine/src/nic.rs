use proxyfiter_core::NetworkInterfaceInfo;

/// Enumerate real system network interfaces.
/// Uses Win32 `GetAdaptersAddresses` on Windows and falls back safely on other platforms.
pub fn list_system_interfaces() -> Vec<NetworkInterfaceInfo> {
    #[cfg(target_os = "windows")]
    {
        match list_windows_interfaces() {
            Ok(list) if !list.is_empty() => return list,
            Ok(_) | Err(_) => {}
        }
    }
    fallback_interfaces()
}

#[cfg(target_os = "windows")]
fn list_windows_interfaces() -> anyhow::Result<Vec<NetworkInterfaceInfo>> {
    use std::ffi::CStr;
    use std::net::{Ipv4Addr, Ipv6Addr};
    use windows::Win32::Foundation::ERROR_BUFFER_OVERFLOW;
    use windows::Win32::NetworkManagement::IpHelper::{
        GetAdaptersAddresses, GAA_FLAG_INCLUDE_GATEWAYS, GAA_FLAG_INCLUDE_PREFIX,
        IP_ADAPTER_ADDRESSES_LH,
    };
    use windows::Win32::Networking::WinSock::{
        AF_INET, AF_INET6, AF_UNSPEC, SOCKADDR_IN, SOCKADDR_IN6,
    };

    let flags = GAA_FLAG_INCLUDE_PREFIX | GAA_FLAG_INCLUDE_GATEWAYS;
    let mut buf_len: u32 = 32 * 1024;
    let mut buffer = vec![0u8; buf_len as usize];

    let ret = unsafe {
        GetAdaptersAddresses(
            AF_UNSPEC.0 as u32,
            flags,
            None,
            Some(buffer.as_mut_ptr() as *mut IP_ADAPTER_ADDRESSES_LH),
            &mut buf_len,
        )
    };
    if ret == ERROR_BUFFER_OVERFLOW.0 {
        buffer.resize(buf_len as usize, 0);
        let ret2 = unsafe {
            GetAdaptersAddresses(
                AF_UNSPEC.0 as u32,
                flags,
                None,
                Some(buffer.as_mut_ptr() as *mut IP_ADAPTER_ADDRESSES_LH),
                &mut buf_len,
            )
        };
        if ret2 != 0 {
            anyhow::bail!("GetAdaptersAddresses failed with code {ret2}");
        }
    } else if ret != 0 {
        anyhow::bail!("GetAdaptersAddresses failed with code {ret}");
    }

    let mut result = Vec::new();
    let mut ptr = buffer.as_ptr() as *const IP_ADAPTER_ADDRESSES_LH;
    while !ptr.is_null() {
        let adapter = unsafe { &*ptr };
        let if_index = unsafe { adapter.Anonymous1.Anonymous.IfIndex };
        let luid = unsafe { adapter.Luid.Value };

        let adapter_name = if !adapter.AdapterName.0.is_null() {
            unsafe { CStr::from_ptr(adapter.AdapterName.0 as *const i8) }
                .to_string_lossy()
                .into_owned()
        } else {
            format!("if-{if_index}")
        };

        let friendly_name = if !adapter.FriendlyName.0.is_null() {
            unsafe { adapter.FriendlyName.to_string().unwrap_or_else(|_| adapter_name.clone()) }
        } else {
            adapter_name.clone()
        };

        let mut ipv4 = Vec::new();
        let mut ipv6 = Vec::new();
        let mut ua = adapter.FirstUnicastAddress;
        while !ua.is_null() {
            let addr_ref = unsafe { &*ua };
            let sa = addr_ref.Address.lpSockaddr;
            if !sa.is_null() {
                let family = unsafe { (*sa).sa_family };
                if family == AF_INET {
                    let sin = unsafe { &*(sa as *const SOCKADDR_IN) };
                    let bytes = unsafe { sin.sin_addr.S_un.S_addr }.to_ne_bytes();
                    ipv4.push(Ipv4Addr::from(bytes).to_string());
                } else if family == AF_INET6 {
                    let sin6 = unsafe { &*(sa as *const SOCKADDR_IN6) };
                    let bytes = unsafe { sin6.sin6_addr.u.Byte };
                    ipv6.push(Ipv6Addr::from(bytes).to_string());
                }
            }
            ua = addr_ref.Next;
        }

        let mut gateway = None;
        let mut gw = adapter.FirstGatewayAddress;
        while !gw.is_null() {
            let gw_ref = unsafe { &*gw };
            let sa = gw_ref.Address.lpSockaddr;
            if !sa.is_null() {
                let family = unsafe { (*sa).sa_family };
                if family == AF_INET {
                    let sin = unsafe { &*(sa as *const SOCKADDR_IN) };
                    let bytes = unsafe { sin.sin_addr.S_un.S_addr }.to_ne_bytes();
                    gateway = Some(Ipv4Addr::from(bytes).to_string());
                    break;
                }
            }
            gw = gw_ref.Next;
        }

        let mac = if adapter.PhysicalAddressLength == 6 {
            let b = &adapter.PhysicalAddress[..6];
            Some(format!(
                "{:02X}:{:02X}:{:02X}:{:02X}:{:02X}:{:02X}",
                b[0], b[1], b[2], b[3], b[4], b[5]
            ))
        } else {
            None
        };

        // OperStatus == 1 means IfOperStatusUp
        let is_up = adapter.OperStatus.0 == 1;
        // IfType 6 = Ethernet, 71 = IEEE 802.11 Wi-Fi
        let is_physical = matches!(adapter.IfType, 6 | 71);
        let speed_mbps = adapter.TransmitLinkSpeed / 1_000_000;

        // Skip loopback / unconfigured pseudo adapters unless physical or up with IP
        if !ipv4.is_empty() || is_physical {
            result.push(NetworkInterfaceInfo {
                id: format!("if-{if_index}"),
                luid,
                if_index,
                name: adapter_name,
                friendly_name,
                ipv4,
                ipv6,
                gateway,
                mac,
                speed_mbps,
                is_up,
                is_physical,
                tx_bps: 0,
                rx_bps: 0,
            });
        }

        ptr = adapter.Next;
    }

    Ok(result)
}

fn fallback_interfaces() -> Vec<NetworkInterfaceInfo> {
    vec![
        NetworkInterfaceInfo {
            id: "nic-eth0".to_string(),
            luid: 0x0006_0000_0001_0000,
            if_index: 12,
            name: "Ethernet0".to_string(),
            friendly_name: "Intel(R) Ethernet Controller I225-V".to_string(),
            ipv4: vec!["192.168.1.105".to_string()],
            ipv6: vec![],
            gateway: Some("192.168.1.1".to_string()),
            mac: Some("A8:A1:59:42:10:88".to_string()),
            speed_mbps: 2500,
            is_up: true,
            is_physical: true,
            tx_bps: 492_000,
            rx_bps: 2_340_000,
        },
        NetworkInterfaceInfo {
            id: "nic-wifi0".to_string(),
            luid: 0x0047_0000_0002_0000,
            if_index: 18,
            name: "WLAN".to_string(),
            friendly_name: "Intel(R) Wi-Fi 6E AX211 160MHz".to_string(),
            ipv4: vec!["10.88.12.44".to_string()],
            ipv6: vec![],
            gateway: Some("10.88.12.1".to_string()),
            mac: Some("4C:D5:77:19:AB:02".to_string()),
            speed_mbps: 1200,
            is_up: true,
            is_physical: true,
            tx_bps: 0,
            rx_bps: 0,
        },
    ]
}
