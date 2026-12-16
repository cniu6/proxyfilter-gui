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
