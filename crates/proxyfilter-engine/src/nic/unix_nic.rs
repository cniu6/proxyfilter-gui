//! Unix (Linux / macOS) network adapter enumeration via `getifaddrs` and
//! socket-level outbound NIC pinning (`SO_BINDTODEVICE` on Linux,
//! `IP_BOUND_IF` / `IPV6_BOUND_IF` on macOS).

use anyhow::{ensure, Context, Result};
use proxyfilter_core::NetworkInterfaceInfo;
use std::collections::BTreeMap;
use std::ffi::{CStr, CString};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::os::unix::io::AsRawFd;

pub(super) struct Binding {
    pub source: SocketAddr,
    #[cfg(target_os = "linux")]
    pub if_name: String,
    #[cfg(target_os = "macos")]
    pub if_index: u32,
}

impl Binding {
    pub fn pin(&self, socket: &impl AsRawFd) -> Result<()> {
        let fd = socket.as_raw_fd();
        #[cfg(target_os = "linux")]
        {
            let cname = CString::new(self.if_name.as_str()).context("无效的网卡名称")?;
            let rc = unsafe {
                libc::setsockopt(
                    fd,
                    libc::SOL_SOCKET,
                    libc::SO_BINDTODEVICE,
                    cname.as_ptr().cast(),
                    (cname.as_bytes_with_nul().len()) as libc::socklen_t,
                )
            };
            if rc != 0 {
                return Err(std::io::Error::last_os_error())
                    .context("Linux SO_BINDTODEVICE 失败（通常需要 CAP_NET_RAW / root 权限）");
            }
            Ok(())
        }
        #[cfg(target_os = "macos")]
        {
            const IP_BOUND_IF: libc::c_int = 25;
            const IPV6_BOUND_IF: libc::c_int = 125;
            let (level, opt) = if self.source.is_ipv4() {
                (libc::IPPROTO_IP, IP_BOUND_IF)
            } else {
                (libc::IPPROTO_IPV6, IPV6_BOUND_IF)
            };
            let idx = self.if_index;
            let rc = unsafe {
                libc::setsockopt(
                    fd,
                    level,
                    opt,
                    (&idx as *const u32).cast(),
                    std::mem::size_of::<u32>() as libc::socklen_t,
                )
            };
            if rc != 0 {
                return Err(std::io::Error::last_os_error())
                    .context("macOS IP_BOUND_IF / IPV6_BOUND_IF 绑定失败");
            }
            Ok(())
        }
        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        {
            let _ = fd;
            anyhow::bail!("当前 Unix 平台不支持套接字级网卡绑定")
        }
    }
}

pub(super) fn adapters() -> Result<Vec<NetworkInterfaceInfo>> {
    struct IfAddrs(std::ptr::NonNull<libc::ifaddrs>);
    impl Drop for IfAddrs {
        fn drop(&mut self) {
            unsafe { libc::freeifaddrs(self.0.as_ptr()) };
        }
    }

    let mut raw = std::mem::MaybeUninit::<*mut libc::ifaddrs>::uninit();
    if unsafe { libc::getifaddrs(raw.as_mut_ptr()) } != 0 {
        return Err(std::io::Error::last_os_error()).context("getifaddrs 调用失败");
    }
    // SAFETY: getifaddrs succeeded and initialized `raw`.
    let Some(ptr) = std::ptr::NonNull::new(unsafe { raw.assume_init() }) else {
        return Ok(Vec::new());
    };
    let head = IfAddrs(ptr);

    let mut map: BTreeMap<String, NetworkInterfaceInfo> = BTreeMap::new();
    let mut cur = Some(head.0);
    while let Some(node) = cur {
        // SAFETY: `head` owns the entire `ifaddrs` list for the duration of this loop.
        let ifa = unsafe { node.as_ref() };
        if !ifa.ifa_name.is_null() {
            if let Ok(name) = unsafe { CStr::from_ptr(ifa.ifa_name) }.to_str() {
                let name = name.to_owned();
                let is_up = (ifa.ifa_flags & (libc::IFF_UP as u32)) != 0;
                let is_loopback = (ifa.ifa_flags & (libc::IFF_LOOPBACK as u32)) != 0;
                let cname = CString::new(name.as_str()).ok();
                let if_index = cname
                    .as_ref()
                    .map(|c| unsafe { libc::if_nametoindex(c.as_ptr()) })
                    .unwrap_or(0);

                let entry = map
                    .entry(name.clone())
                    .or_insert_with(|| NetworkInterfaceInfo {
                        id: name.clone(),
                        luid: u64::from(if_index),
                        if_index,
                        name: name.clone(),
                        friendly_name: name.clone(),
                        ipv4: Vec::new(),
                        ipv6: Vec::new(),
                        gateway: None,
                        mac: None,
                        speed_mbps: 0,
                        is_up,
                        is_physical: !is_loopback
                            && !name.starts_with("utun")
                            && !name.starts_with("tun"),
                    });
                entry.is_up = entry.is_up || is_up;

                if !ifa.ifa_addr.is_null() {
                    let family = unsafe { (*ifa.ifa_addr).sa_family } as i32;
                    if family == libc::AF_INET {
                        let sin = unsafe { &*(ifa.ifa_addr.cast::<libc::sockaddr_in>()) };
                        let ip = Ipv4Addr::from(u32::from_be(sin.sin_addr.s_addr));
                        let s = ip.to_string();
                        if !entry.ipv4.contains(&s) {
                            entry.ipv4.push(s);
                        }
                    } else if family == libc::AF_INET6 {
                        let sin6 = unsafe { &*(ifa.ifa_addr.cast::<libc::sockaddr_in6>()) };
                        let octets = clear_kame_scope(sin6.sin6_addr.s6_addr);
                        let ip = Ipv6Addr::from(octets);
                        let s = ip.to_string();
                        if !entry.ipv6.contains(&s) {
                            entry.ipv6.push(s);
                        }
                    }
                }
            }
        }
        cur = std::ptr::NonNull::new(ifa.ifa_next);
    }

    Ok(map.into_values().collect())
}

#[cfg(target_os = "macos")]
fn clear_kame_scope(mut octets: [u8; 16]) -> [u8; 16] {
    // BSD/macOS KAME embeds the 16-bit interface scope index in bytes [2..4]
    // of link-local (fe80::/10) addresses; clear it so the IP is valid.
    if octets[0] == 0xfe && (octets[1] & 0xc0) == 0x80 {
        octets[2] = 0;
        octets[3] = 0;
    }
    octets
}

#[cfg(not(target_os = "macos"))]
fn clear_kame_scope(octets: [u8; 16]) -> [u8; 16] {
    octets
}

pub(super) async fn select(target: SocketAddr, id: &str) -> Result<Binding> {
    ensure!(!id.is_empty(), "未选择出站网卡");
    let id = id.to_owned();
    tokio::task::spawn_blocking(move || {
        let nic = adapters()?
            .into_iter()
            .find(|n| n.id.eq_ignore_ascii_case(&id) || n.name.eq_ignore_ascii_case(&id))
            .ok_or(super::NicMissingOrOffline("找不到指定网卡，请重新选择"))?;
        if !nic.is_up {
            return Err(super::NicMissingOrOffline("指定网卡未连接").into());
        }
        ensure!(nic.if_index != 0, "指定网卡索引无效");

        let ip = target.ip();
        ensure!(
            !ip.is_unspecified() && !ip.is_multicast() && ip == ip.to_canonical(),
            "目标不是受支持的单播地址"
        );
        let candidates = match target {
            SocketAddr::V4(_) => &nic.ipv4,
            SocketAddr::V6(_) => &nic.ipv6,
        };
        let has_any_usable_addr = super::has_non_link_local_addr(&nic.ipv4, &nic.ipv6);
        let local = candidates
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
                v6.set_scope_id(nic.if_index);
            }
        }
        Ok(Binding {
            source,
            #[cfg(target_os = "linux")]
            if_name: nic.name,
            #[cfg(target_os = "macos")]
            if_index: nic.if_index,
        })
    })
    .await?
}
