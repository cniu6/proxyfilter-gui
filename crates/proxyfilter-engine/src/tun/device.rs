//! Platform-neutral Layer-3 TUN device abstraction plus an in-memory
//! `MockTunDevice` for headless packet-stack verification.

use anyhow::Result;
use parking_lot::{Condvar, Mutex};
use std::collections::VecDeque;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::time::Duration;

/// Configuration for bringing up a Layer-3 virtual TUN interface.
#[derive(Debug, Clone)]
pub struct TunConfig {
    pub name: String,
    pub mtu: u16,
    pub ipv4_addr: Ipv4Addr,
    pub ipv4_prefix: u8,
    pub ipv6_addr: Ipv6Addr,
    pub ipv6_prefix: u8,
    /// Upstream proxy server IPs that must be pinned to the physical gateway
    /// with `/32` (or `/128`) bypass routes so outbound proxy hops never loop.
    pub bypass_ips: Vec<IpAddr>,
    /// How the stack keeps its own outbound sockets off the TUN routes. Set
    /// from the opened device, never guessed before the routes exist.
    pub outbound_guard: OutboundGuard,
}

/// Marks the engine's own upstream sockets so the OS routes them through the
/// physical network instead of back into the TUN adapter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum OutboundGuard {
    /// No marking (tests and mock devices).
    #[default]
    None,
    /// Linux `SO_MARK`; the TUN policy rule skips packets with this mark.
    FwMark(u32),
    /// Pin to the physical interface index: macOS `IP_BOUND_IF` /
    /// `IPV6_BOUND_IF`, Windows `IP_UNICAST_IF` (IPv4 only, because the
    /// Windows adapter only captures IPv4 routes).
    BoundInterface(u32),
}

impl OutboundGuard {
    /// Apply the guard to a socket before it connects or sends.
    #[cfg(unix)]
    pub fn protect(&self, socket: &impl std::os::fd::AsRawFd, ipv6: bool) -> std::io::Result<()> {
        let fd = socket.as_raw_fd();
        let (level, name, value) = match *self {
            Self::None => return Ok(()),
            #[cfg(target_os = "linux")]
            Self::FwMark(mark) => (libc::SOL_SOCKET, libc::SO_MARK, mark),
            #[cfg(target_os = "macos")]
            Self::BoundInterface(index) => {
                const IP_BOUND_IF: libc::c_int = 25;
                const IPV6_BOUND_IF: libc::c_int = 125;
                if ipv6 {
                    (libc::IPPROTO_IPV6, IPV6_BOUND_IF, index)
                } else {
                    (libc::IPPROTO_IP, IP_BOUND_IF, index)
                }
            }
            #[allow(unreachable_patterns)]
            _ => {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::Unsupported,
                    "当前平台不支持该出站防回环方式",
                ))
            }
        };
        let _ = ipv6;
        // SAFETY: `value` outlives the call and the length matches its type.
        let rc = unsafe {
            libc::setsockopt(
                fd,
                level,
                name,
                (&value as *const u32).cast(),
                std::mem::size_of::<u32>() as libc::socklen_t,
            )
        };
        if rc == 0 {
            Ok(())
        } else {
            Err(std::io::Error::last_os_error())
        }
    }

    /// Windows pins IPv4 sockets to the physical interface so the split
    /// default routes on the Wintun adapter cannot capture them again.
    #[cfg(windows)]
    pub fn protect(
        &self,
        socket: &impl std::os::windows::io::AsRawSocket,
        ipv6: bool,
    ) -> std::io::Result<()> {
        use windows::Win32::Networking::WinSock::{
            setsockopt, WSAGetLastError, IPPROTO_IP, IP_UNICAST_IF, SOCKET, SOCKET_ERROR,
        };
        let Self::BoundInterface(index) = *self else {
            return Ok(());
        };
        if ipv6 {
            return Ok(());
        }
        // Winsock's IPv4 option takes the index as a DWORD in network byte order.
        let value = index.to_be_bytes();
        let handle = SOCKET(socket.as_raw_socket() as usize);
        // SAFETY: `value` outlives the call; Winsock copies the four bytes.
        if unsafe { setsockopt(handle, IPPROTO_IP.0, IP_UNICAST_IF, Some(&value)) } == SOCKET_ERROR
        {
            let code = unsafe { WSAGetLastError().0 };
            return Err(std::io::Error::from_raw_os_error(code));
        }
        Ok(())
    }

    #[cfg(not(any(unix, windows)))]
    pub fn protect<T>(&self, _socket: &T, _ipv6: bool) -> std::io::Result<()> {
        Ok(())
    }
}

impl Default for TunConfig {
    fn default() -> Self {
        Self {
            name: "ProxyFilterTUN".to_owned(),
            mtu: 1500,
            ipv4_addr: Ipv4Addr::new(198, 18, 0, 1),
            ipv4_prefix: 16,
            ipv6_addr: Ipv6Addr::new(0xfd00, 0x0198, 0x0018, 0, 0, 0, 0, 1),
            ipv6_prefix: 64,
            bypass_ips: Vec::new(),
            outbound_guard: OutboundGuard::None,
        }
    }
}

impl TunConfig {
    pub fn from_engine_params(name: &str, mtu: u16, bypass_ips: Vec<IpAddr>) -> Self {
        let mut cfg = Self::default();
        if !name.trim().is_empty() {
            cfg.name = name.trim().to_owned();
        }
        cfg.mtu = mtu.clamp(1280, 9000);
        cfg.bypass_ips = bypass_ips;
        cfg
    }
}

/// Raw IPv4/IPv6 packet transport backed by Wintun, `/dev/net/tun`, `utun`, or `MockTunDevice`.
pub trait TunDevice: Send + Sync {
    fn name(&self) -> &str;
    fn mtu(&self) -> usize;
    /// Pop the next inbound raw IP packet without blocking (`Ok(None)` if empty).
    fn try_recv(&self) -> Result<Option<Vec<u8>>>;
    /// Wait up to `timeout` until an inbound packet may be ready.
    fn wait_readable(&self, timeout: Duration);
    /// Inject a raw IP packet back into the host OS network stack.
    fn send(&self, packet: &[u8]) -> Result<()>;
    /// Guard the stack must put on its own outbound sockets for this device.
    fn outbound_guard(&self) -> OutboundGuard {
        OutboundGuard::None
    }
}

/// Thread-safe in-memory TUN device used for deterministic headless packet tests.
pub struct MockTunDevice {
    name: String,
    mtu: usize,
    inbound: Mutex<VecDeque<Vec<u8>>>,
    inbound_ready: Condvar,
    outbound: Mutex<VecDeque<Vec<u8>>>,
}

impl MockTunDevice {
    pub fn new(mtu: usize) -> Self {
        Self {
            name: "mock-tun0".to_owned(),
            mtu,
            inbound: Mutex::new(VecDeque::new()),
            inbound_ready: Condvar::new(),
            outbound: Mutex::new(VecDeque::new()),
        }
    }

    /// Enqueue a simulated packet coming from the host OS into the TUN stack.
    pub fn inject_from_host(&self, packet: Vec<u8>) {
        self.inbound.lock().push_back(packet);
        self.inbound_ready.notify_one();
    }

    /// Pop the next packet sent by the TUN stack back to the host OS.
    pub fn take_to_host(&self) -> Option<Vec<u8>> {
        self.outbound.lock().pop_front()
    }
}

impl TunDevice for MockTunDevice {
    fn name(&self) -> &str {
        &self.name
    }

    fn mtu(&self) -> usize {
        self.mtu
    }

    fn try_recv(&self) -> Result<Option<Vec<u8>>> {
        Ok(self.inbound.lock().pop_front())
    }

    fn wait_readable(&self, timeout: Duration) {
        let mut guard = self.inbound.lock();
        if guard.is_empty() {
            self.inbound_ready.wait_for(&mut guard, timeout);
        }
    }

    fn send(&self, packet: &[u8]) -> Result<()> {
        self.outbound.lock().push_back(packet.to_vec());
        Ok(())
    }
}
