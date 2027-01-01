//! Platform-neutral Layer-3 TUN device abstraction plus an in-memory
//! `MockTunDevice` for headless packet-stack verification.

use anyhow::Result;
#[cfg(test)]
use parking_lot::{Condvar, Mutex};
#[cfg(test)]
use std::collections::VecDeque;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;
use std::time::Duration;

/// Adapter addresses for the tunnel, the first free one wins. Proxy programs
/// with a tunnel of their own take 198.18.0.0/15 (Clash/mihomo, Surge) or
/// 172.18-19.x (sing-box front ends), and Windows gives one address to one
/// adapter only: sharing it left whichever tunnel came second dead.
pub(crate) const TUN_IPV4_CANDIDATES: [Ipv4Addr; 4] = [
    Ipv4Addr::new(172, 31, 255, 253),
    Ipv4Addr::new(172, 29, 255, 253),
    Ipv4Addr::new(10, 255, 255, 253),
    Ipv4Addr::new(192, 168, 255, 253),
];
const TUN_IPV4_PREFIX: u8 = 30;

/// The adapter address of the tunnel started last, as bits; 0 before that.
static ACTIVE_TUN_IPV4: AtomicU32 = AtomicU32::new(0);

/// The address our running tunnel sends from.
#[cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))]
pub(crate) fn active_tun_ipv4() -> Ipv4Addr {
    match ACTIVE_TUN_IPV4.load(Ordering::Relaxed) {
        0 => TUN_IPV4_CANDIDATES[0],
        bits => Ipv4Addr::from(bits),
    }
}

pub(crate) fn set_active_tun_ipv4(address: Ipv4Addr) {
    ACTIVE_TUN_IPV4.store(address.into(), Ordering::Relaxed);
}

/// The first candidate whose subnet holds none of the addresses `in_use`.
pub(crate) fn free_tun_ipv4(in_use: &[Ipv4Addr]) -> Option<Ipv4Addr> {
    let mask = u32::MAX << (32 - u32::from(TUN_IPV4_PREFIX));
    TUN_IPV4_CANDIDATES.into_iter().find(|candidate| {
        in_use
            .iter()
            .all(|used| u32::from(*used) & mask != u32::from(*candidate) & mask)
    })
}

/// Configuration for bringing up a Layer-3 virtual TUN interface.
#[derive(Debug, Clone)]
pub struct TunConfig {
    pub name: String,
    pub mtu: u16,
    pub ipv4_addr: Ipv4Addr,
    pub ipv4_prefix: u8,
    pub ipv6_addr: Ipv6Addr,
    pub ipv6_prefix: u8,
    /// Explicit user opt-in to take over IPv6 traffic. The stack always
    /// understands IPv6 packets; installing host IPv6 routes is a separate,
    /// revocable action and must never happen for an old (v4-only) config.
    pub ipv6_enabled: bool,
    /// Upstream proxy server IPs that must be pinned to the physical gateway
    /// with `/32` (or `/128`) bypass routes so outbound proxy hops never loop.
    pub bypass_ips: Vec<IpAddr>,
    /// How the stack keeps its own outbound sockets off the TUN routes. Set
    /// from the opened device, never guessed before the routes exist.
    pub outbound_guard: OutboundGuard,
    /// Two-tier adaptive TCP buffer sizing for the `smoltcp` stack.
    pub buffer: proxyfilter_core::tun_tuning::TunBufferConfig,
}

/// Whether a route of `prefix_len` wins over the tunnel's two `/1` halves by
/// longest match, so its destination never enters the tunnel on its own.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn beats_split_routes(prefix_len: u8) -> bool {
    prefix_len > 1
}

/// Whether the system, asked for a route to `ip`, would send from an address
/// other than the tunnel's: a connected network, a static route or a VPN.
/// Connecting a UDP socket only looks the route up; nothing is sent. IPv4
/// only: IPv6 source selection may pick another adapter's address for a
/// destination that still enters the tunnel.
#[cfg(any(target_os = "macos", test))]
fn leaves_outside_tunnel(ip: IpAddr, tunnel: Ipv4Addr) -> bool {
    let IpAddr::V4(ip) = ip.to_canonical() else {
        return false;
    };
    std::net::UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))
        .and_then(|probe| {
            probe.connect((ip, 9))?;
            probe.local_addr()
        })
        .is_ok_and(|source| source.ip() != IpAddr::V4(tunnel) && !source.ip().is_unspecified())
}

/// Marks or pins the engine's own upstream sockets so the OS routes them
/// through the physical network instead of back into the TUN adapter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum OutboundGuard {
    /// No marking or pinning (tests, or when no TUN split routes are active).
    #[default]
    None,
    /// Linux `SO_MARK`; the TUN policy rule skips packets with this mark.
    FwMark(u32),
    /// macOS `IP_BOUND_IF` / `IPV6_BOUND_IF` to the physical interface index.
    BoundInterface(u32),
    /// macOS per-family physical interface indices, used when the v4 and v6
    /// default routes leave through different adapters. `None` for v6 means
    /// "no v6 upstream pinning"; hosts without v6 still run IPv4-only.
    MacBoundInterfaces { v4: u32, v6: Option<u32> },
    /// Windows `IP_UNICAST_IF` / `IPV6_UNICAST_IF` pinned to the physical
    /// default interface indices discovered before installing TUN split routes.
    WindowsUnicastIf { v4: u32, v6: Option<u32> },
}

impl OutboundGuard {
    /// Whether this guard must still be applied when a rule or node already
    /// binds the socket to an explicit `DirectNic` / `via_nic` interface.
    ///
    /// Linux `SO_MARK` is orthogonal to `SO_BINDTODEVICE` and still needed to
    /// skip the TUN policy routing table; Windows/macOS interface pinning would
    /// overwrite the caller's explicit NIC binding.
    pub fn applies_with_explicit_nic(&self) -> bool {
        matches!(self, Self::FwMark(_))
    }

    /// Apply the guard to a socket before it connects or sends.
    #[cfg(unix)]
    pub fn protect(
        &self,
        socket: &impl std::os::fd::AsRawFd,
        target: SocketAddr,
    ) -> std::io::Result<()> {
        let ip = target.ip().to_canonical();
        if matches!(
            self,
            Self::BoundInterface(_)
                | Self::MacBoundInterfaces { .. }
                | Self::WindowsUnicastIf { .. }
        ) && ip.is_loopback()
        {
            return Ok(());
        }
        // A network with its own route past the tunnel may hang off another
        // adapter than the pinned one; leave it to the route table.
        #[cfg(target_os = "macos")]
        if matches!(
            self,
            Self::BoundInterface(1..) | Self::MacBoundInterfaces { v4: 1.., .. }
        ) && leaves_outside_tunnel(ip, active_tun_ipv4())
        {
            return Ok(());
        }
        let (level, name, value) = match *self {
            Self::None => return Ok(()),
            #[cfg(target_os = "linux")]
            Self::FwMark(mark) => (libc::SOL_SOCKET, libc::SO_MARK, mark),
            #[cfg(target_os = "macos")]
            Self::BoundInterface(index) => {
                if index == 0 {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::InvalidInput,
                        "无效的物理网卡接口索引",
                    ));
                }
                const IP_BOUND_IF: libc::c_int = 25;
                const IPV6_BOUND_IF: libc::c_int = 125;
                let (live_v4, live_v6) = super::unix_tun::resolve_mac_egress(index, Some(index));
                if ip.is_ipv6() {
                    (libc::IPPROTO_IPV6, IPV6_BOUND_IF, live_v6.unwrap_or(index))
                } else {
                    (libc::IPPROTO_IP, IP_BOUND_IF, live_v4)
                }
            }
            #[cfg(target_os = "macos")]
            Self::MacBoundInterfaces { v4, v6 } => {
                const IP_BOUND_IF: libc::c_int = 25;
                const IPV6_BOUND_IF: libc::c_int = 125;
                let (live_v4, live_v6) = super::unix_tun::resolve_mac_egress(v4, v6);
                let index = if ip.is_ipv6() {
                    match live_v6 {
                        Some(index) if index != 0 => index,
                        _ => return Ok(()), // no physical v6 gateway; do not pin
                    }
                } else if live_v4 != 0 {
                    live_v4
                } else {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::InvalidInput,
                        "无效的 IPv4 物理网卡接口索引",
                    ));
                };
                if ip.is_ipv6() {
                    (libc::IPPROTO_IPV6, IPV6_BOUND_IF, index)
                } else {
                    (libc::IPPROTO_IP, IP_BOUND_IF, index)
                }
            }
            _ => {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::Unsupported,
                    "当前平台不支持该出站防回环方式",
                ))
            }
        };
        let fd = socket.as_raw_fd();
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

    /// Apply the guard to a WinSock socket before it connects or sends.
    #[cfg(windows)]
    pub fn protect(
        &self,
        socket: &impl std::os::windows::io::AsRawSocket,
        target: SocketAddr,
    ) -> std::io::Result<()> {
        use windows::Win32::Networking::WinSock::SOCKET;

        let ip = target.ip().to_canonical();
        if matches!(
            self,
            Self::BoundInterface(_)
                | Self::MacBoundInterfaces { .. }
                | Self::WindowsUnicastIf { .. }
        ) && ip.is_loopback()
        {
            return Ok(());
        }
        match *self {
            Self::None => Ok(()),
            Self::WindowsUnicastIf { v4, v6 } => {
                // A local or statically routed network may hang off another
                // adapter; leave those to the route table.
                if super::windows_wintun::routed_around_tunnel(ip) {
                    return Ok(());
                }
                let handle = SOCKET(socket.as_raw_socket() as usize);
                super::windows_egress::protect_socket(handle, v4, v6, target)
            }
            Self::FwMark(_) | Self::BoundInterface(_) | Self::MacBoundInterfaces { .. } => {
                Err(std::io::Error::new(
                    std::io::ErrorKind::Unsupported,
                    "当前平台不支持该出站防回环方式",
                ))
            }
        }
    }

    /// Preferred physical local IP to pre-bind on Windows TUN outbound UDP sockets.
    pub fn preferred_bind_ip(&self, target: SocketAddr) -> Option<IpAddr> {
        #[cfg(windows)]
        {
            let ip = target.ip().to_canonical();
            if ip.is_loopback() || super::windows_wintun::routed_around_tunnel(ip) {
                return None;
            }
            if let Self::WindowsUnicastIf { v4, v6 } = *self {
                return super::windows_egress::bind_source_ip(v4, v6, target);
            }
        }
        #[cfg(not(windows))]
        let _ = target;
        None
    }

    /// Whether `ip` bypasses the tunnel on its own (loopback, LAN, static
    /// route, or secondary NIC) and must not be pinned to the WAN egress.
    pub fn routed_around_tunnel(&self, ip: IpAddr) -> bool {
        let ip = ip.to_canonical();
        match *self {
            Self::None | Self::FwMark(_) => false,
            Self::BoundInterface(_) | Self::MacBoundInterfaces { .. } => {
                #[cfg(target_os = "macos")]
                {
                    ip.is_loopback() || leaves_outside_tunnel(ip, active_tun_ipv4())
                }
                #[cfg(not(target_os = "macos"))]
                {
                    ip.is_loopback()
                }
            }
            Self::WindowsUnicastIf { .. } => {
                #[cfg(windows)]
                {
                    ip.is_loopback() || super::windows_wintun::routed_around_tunnel(ip)
                }
                #[cfg(not(windows))]
                {
                    ip.is_loopback()
                }
            }
        }
    }

    /// Monotonic egress generation counter for detecting physical interface,
    /// source IP, or gateway switches on long-lived direct UDP sockets.
    pub fn egress_generation(&self) -> u64 {
        match *self {
            #[cfg(windows)]
            Self::WindowsUnicastIf { .. } => super::windows_egress::egress_generation(),
            #[cfg(target_os = "macos")]
            Self::BoundInterface(_) | Self::MacBoundInterfaces { .. } => {
                super::unix_tun::mac_egress_generation()
            }
            _ => 0,
        }
    }

    /// Active physical egress interface MTU (`NlMtu`) for IPv4 or IPv6, if known.
    pub fn physical_mtu(&self, is_ipv6: bool) -> Option<u16> {
        #[cfg(windows)]
        if matches!(self, Self::WindowsUnicastIf { .. }) {
            return super::windows_egress::physical_mtu(is_ipv6);
        }
        #[cfg(not(windows))]
        let _ = is_ipv6;
        None
    }

    /// Fallback no-op on targets that are neither Unix nor Windows.
    #[cfg(not(any(unix, windows)))]
    pub fn protect<T>(&self, _socket: &T, _target: SocketAddr) -> std::io::Result<()> {
        Ok(())
    }
}

impl Default for TunConfig {
    fn default() -> Self {
        Self {
            name: "ProxyFilterTUN".to_owned(),
            mtu: 9000,
            ipv4_addr: TUN_IPV4_CANDIDATES[0],
            ipv4_prefix: TUN_IPV4_PREFIX,
            ipv6_addr: Ipv6Addr::new(0xfd00, 0x0198, 0x0018, 0, 0, 0, 0, 1),
            ipv6_prefix: 64,
            ipv6_enabled: false,
            bypass_ips: Vec::new(),
            outbound_guard: OutboundGuard::None,
            buffer: proxyfilter_core::tun_tuning::TunBufferConfig::default(),
        }
    }
}

impl TunConfig {
    /// `ipv6` is the explicit opt-in from EngineContext. It defaults to false
    /// for old configurations and must never be inferred from the stack's
    /// address pool.
    pub fn from_engine_params(name: &str, mtu: u16, bypass_ips: Vec<IpAddr>, ipv6: bool) -> Self {
        let mut cfg = Self::default();
        if !name.trim().is_empty() {
            cfg.name = name.trim().to_owned();
        }
        cfg.mtu = mtu.clamp(1280, 9000);
        cfg.bypass_ips = bypass_ips;
        cfg.ipv6_enabled = ipv6;
        cfg
    }
}

/// Cuts a `wait_readable` short. Work for the tunnel also finishes away from
/// the device (relay tasks, the owner lookup), and the packet thread must not
/// sleep through it: Windows rounds a short wait up to its 15.6 ms tick.
pub type Waker = Arc<dyn Fn() + Send + Sync>;

/// Dekker-style lost-wake-free gate guarding an OS wake event or pipe.
///
/// While the packet thread is actively processing, `signal` only flips `woken`
/// with a `SeqCst` exchange and skips the kernel `SetEvent` / `write` syscall.
#[derive(Default)]
pub struct WakeControl {
    sleeping: AtomicBool,
    woken: AtomicBool,
}

impl WakeControl {
    /// Prepare to block on the OS handle. Returns `true` if a wake arrived
    /// since the last attempt and the caller should skip waiting altogether.
    #[inline]
    pub fn begin_sleep(&self) -> bool {
        self.sleeping.store(true, Ordering::SeqCst);
        if self.woken.swap(false, Ordering::SeqCst) {
            self.sleeping.store(false, Ordering::Release);
            return true;
        }
        false
    }

    /// Exit the sleeping state after the OS wait returns.
    #[inline]
    pub fn end_sleep(&self) {
        self.sleeping.store(false, Ordering::Release);
        self.woken.store(false, Ordering::Relaxed);
    }

    /// Record a pending wake. Invokes `os_signal` only when the packet thread
    /// is actually parked in (or entering) the OS wait.
    #[inline]
    pub fn signal(&self, os_signal: impl FnOnce()) {
        self.woken.store(true, Ordering::SeqCst);
        if self.sleeping.load(Ordering::SeqCst) {
            os_signal();
        }
    }
}

/// Raw IPv4/IPv6 packet transport backed by Wintun, `/dev/net/tun`, `utun`, or `MockTunDevice`.
pub trait TunDevice: Send + Sync {
    fn name(&self) -> &str;
    fn mtu(&self) -> usize;
    /// Pop the next inbound raw IP packet without blocking (`Ok(None)` if empty).
    fn try_recv(&self) -> Result<Option<Vec<u8>>>;
    /// Borrow the next inbound raw IP packet without copying when supported.
    fn try_recv_with(&self, f: &mut dyn FnMut(&[u8])) -> Result<bool> {
        match self.try_recv()? {
            Some(pkt) => {
                f(&pkt);
                Ok(true)
            }
            None => Ok(false),
        }
    }
    /// Wait up to `timeout` until an inbound packet may be ready.
    fn wait_readable(&self, timeout: Duration);
    /// Ends the running or the next `wait_readable` early.
    fn waker(&self) -> Waker {
        Arc::new(|| {})
    }
    /// Inject a raw IP packet back into the host OS network stack.
    fn send(&self, packet: &[u8]) -> Result<()>;
    /// Write a raw IP packet of length `len` directly into the device buffer when supported.
    fn send_with(&self, len: usize, f: &mut dyn FnMut(&mut [u8])) -> Result<()> {
        let mut buf = vec![0u8; len];
        f(&mut buf);
        self.send(&buf)
    }
    /// Another tunnel has since taken the traffic in a way we cannot share; the
    /// stack then steps aside. Cheap enough to ask on every turn.
    fn displaced(&self) -> bool {
        false
    }
    /// Take one pending informational notice (such as a physical egress switch).
    fn take_egress_notice(&self) -> Option<String> {
        None
    }
    /// Guard the stack must put on its own outbound sockets for this device.
    fn outbound_guard(&self) -> OutboundGuard {
        OutboundGuard::None
    }
    /// Synchronize upstream proxy host bypass routes (`/32` / `/128`) after a
    /// live policy/node reload. Platforms without per-host bypass routes keep
    /// the default no-op.
    fn sync_bypass_ips(&self, _ips: &[IpAddr]) {}
}

/// Thread-safe in-memory TUN device used for deterministic headless packet tests.
#[cfg(test)]
pub struct MockTunDevice {
    name: String,
    mtu: usize,
    inbound: Mutex<VecDeque<Vec<u8>>>,
    inbound_ready: Condvar,
    outbound: Mutex<VecDeque<Vec<u8>>>,
}

#[cfg(test)]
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

#[cfg(test)]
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

#[cfg(test)]
mod tests {
    use super::{leaves_outside_tunnel, OutboundGuard};
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

    #[test]
    fn the_tunnel_never_takes_an_address_another_tunnel_uses() {
        let fake = ipnet::Ipv4Net::new(Ipv4Addr::new(198, 18, 0, 0), 15).unwrap();
        assert!(super::TUN_IPV4_CANDIDATES.iter().all(|c| !fake.contains(c)));
        let first = super::TUN_IPV4_CANDIDATES[0];
        let clash = [Ipv4Addr::new(198, 18, 0, 1), Ipv4Addr::new(192, 168, 1, 2)];
        assert_eq!(super::free_tun_ipv4(&clash), Some(first));
        // Any address of the same /30 counts, not only the same one.
        let beside = [Ipv4Addr::new(172, 31, 255, 254)];
        assert_eq!(
            super::free_tun_ipv4(&beside),
            Some(super::TUN_IPV4_CANDIDATES[1])
        );
        assert_eq!(super::free_tun_ipv4(&super::TUN_IPV4_CANDIDATES), None);
    }

    #[test]
    fn a_destination_sent_from_another_address_bypasses_the_pin() {
        let loopback = IpAddr::V4(Ipv4Addr::LOCALHOST);
        let tunnel = Ipv4Addr::new(198, 18, 0, 1);
        assert!(leaves_outside_tunnel(loopback, tunnel));
        // Sent from the tunnel's own address: it goes into the tunnel.
        assert!(!leaves_outside_tunnel(loopback, Ipv4Addr::LOCALHOST));
        assert!(!leaves_outside_tunnel(Ipv6Addr::LOCALHOST.into(), tunnel));
    }

    #[test]
    fn wake_control_skips_os_signal_when_busy_and_never_loses_a_wake() {
        let gate = super::WakeControl::default();
        let os_signals = std::sync::atomic::AtomicUsize::new(0);
        // Busy thread: records wake without invoking OS signal.
        gate.signal(|| {
            os_signals.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        });
        assert_eq!(os_signals.load(std::sync::atomic::Ordering::Relaxed), 0);
        // Next sleep attempt sees the recorded wake and returns true immediately.
        assert!(gate.begin_sleep());
        // Now no wake is pending; entering sleep returns false and signals invoke OS wakeup.
        assert!(!gate.begin_sleep());
        gate.signal(|| {
            os_signals.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        });
        assert_eq!(os_signals.load(std::sync::atomic::Ordering::Relaxed), 1);
        gate.end_sleep();
    }

    #[test]
    fn applies_with_explicit_nic_is_true_only_for_fwmark() {
        assert!(!OutboundGuard::None.applies_with_explicit_nic());
        assert!(OutboundGuard::FwMark(0x1898).applies_with_explicit_nic());
        assert!(!OutboundGuard::BoundInterface(7).applies_with_explicit_nic());
        assert!(
            !OutboundGuard::MacBoundInterfaces { v4: 7, v6: Some(8) }.applies_with_explicit_nic()
        );
        assert!(!OutboundGuard::WindowsUnicastIf { v4: 7, v6: Some(7) }.applies_with_explicit_nic());
    }

    #[test]
    fn protect_skips_loopback_targets_for_interface_guards() {
        let sock = std::net::UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let guards = [
            OutboundGuard::None,
            OutboundGuard::BoundInterface(999_999),
            OutboundGuard::WindowsUnicastIf {
                v4: 999_999,
                v6: Some(999_999),
            },
        ];
        let loopback_targets = [
            SocketAddr::from((Ipv4Addr::LOCALHOST, 7897)),
            SocketAddr::from((Ipv6Addr::LOCALHOST, 7897)),
            SocketAddr::from((Ipv4Addr::LOCALHOST.to_ipv6_mapped(), 7897)),
        ];
        for guard in guards {
            for target in loopback_targets {
                guard
                    .protect(&sock, target)
                    .expect("loopback target must bypass interface pinning");
            }
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn bound_interface_rejects_zero_index_on_macos() {
        let sock = std::net::UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        assert_eq!(
            OutboundGuard::BoundInterface(0)
                .protect(&sock, SocketAddr::from(([1, 1, 1, 1], 443)))
                .unwrap_err()
                .kind(),
            std::io::ErrorKind::InvalidInput
        );
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn windows_unicast_if_pins_ephemeral_tcp_and_udp_sockets() {
        let Ok(adapters) = crate::nic::try_list_system_interfaces() else {
            return;
        };
        let Some(live) = adapters.into_iter().find(|nic| {
            nic.is_up
                && nic.if_index != 0
                && nic.ipv4.iter().any(|ip| {
                    ip.parse::<Ipv4Addr>()
                        .is_ok_and(|addr| !addr.is_loopback() && !addr.is_unspecified())
                })
        }) else {
            return;
        };

        let guard = OutboundGuard::WindowsUnicastIf {
            v4: live.if_index,
            v6: None,
        };
        let tcp = tokio::net::TcpSocket::new_v4().unwrap();
        guard
            .protect(&tcp, SocketAddr::from(([1, 1, 1, 1], 443)))
            .expect("IP_UNICAST_IF must succeed on live UP IPv4 adapter for TcpSocket");

        let udp = tokio::net::UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))
            .await
            .unwrap();
        guard
            .protect(&udp, SocketAddr::from(([1, 1, 1, 1], 53)))
            .expect("IP_UNICAST_IF must succeed on live UP IPv4 adapter for UdpSocket");

        // `v6: None` is a clean no-op for IPv6 targets on IPv4-only hosts.
        guard
            .protect(
                &udp,
                SocketAddr::from((
                    Ipv6Addr::new(0x2001, 0x4860, 0x4860, 0, 0, 0, 0, 0x8888),
                    53,
                )),
            )
            .expect("v6: None must be a no-op");

        // Zero interface indices must be rejected instead of silently unpinning.
        let invalid_v4 = OutboundGuard::WindowsUnicastIf { v4: 0, v6: None };
        assert_eq!(
            invalid_v4
                .protect(&tcp, SocketAddr::from(([1, 1, 1, 1], 443)))
                .unwrap_err()
                .kind(),
            std::io::ErrorKind::InvalidInput
        );
        let invalid_v6 = OutboundGuard::WindowsUnicastIf {
            v4: live.if_index,
            v6: Some(0),
        };
        assert_eq!(
            invalid_v6
                .protect(
                    &udp,
                    SocketAddr::from((
                        Ipv6Addr::new(0x2001, 0x4860, 0x4860, 0, 0, 0, 0, 0x8888),
                        53
                    )),
                )
                .unwrap_err()
                .kind(),
            std::io::ErrorKind::InvalidInput
        );
    }
}
