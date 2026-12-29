//! What the NAT engine needs from a packet driver: outbound IP packets in, and
//! the same or rewritten packets back out. WinDivert and WinpkFilter each
//! provide it, so both engines share every routing decision.

use anyhow::Result;
use proxyfilter_core::EngineMode;

/// Where a packet came from, and where to hand it back.
pub(crate) trait PacketAddr: Copy + Default + Send + Sync + 'static {
    fn set_outbound(&mut self, outbound: bool);
    /// Mark a packet of our own making, so it is not captured again.
    fn set_impostor(&mut self, impostor: bool);
    fn mark_checksums_valid(&mut self);
    /// Whether the driver guarantees valid L3/L4 checksums for incremental RFC 1624 patching.
    fn checksums_valid(&self, _proto: u8, _is_ipv6: bool) -> bool {
        false
    }
}

/// Stops a capture and wakes its blocked `recv`.
pub(crate) trait PacketStop: Send + Sync {
    fn shutdown(&self);
}

/// Packets on their way back to the driver, collected so that a driver which
/// can take several in one call gets them that way.
pub(crate) struct Outbox<A> {
    pub(crate) bytes: Vec<u8>,
    pub(crate) addrs: Vec<A>,
    /// Length of each packet in `bytes`, and whether it needs its checksums.
    pub(crate) parts: Vec<(usize, bool)>,
}

impl<A: PacketAddr> Outbox<A> {
    pub(crate) fn new() -> Self {
        Self {
            bytes: Vec::with_capacity(64 * 1024),
            addrs: Vec::with_capacity(64),
            parts: Vec::with_capacity(64),
        }
    }

    pub(crate) fn push(&mut self, packet: &[u8], addr: A, recalc: bool) {
        self.bytes.extend_from_slice(packet);
        self.addrs.push(addr);
        self.parts.push((packet.len(), recalc));
    }

    pub(crate) fn clear(&mut self) {
        self.bytes.clear();
        self.addrs.clear();
        self.parts.clear();
    }
}

pub(crate) trait PacketIo: PacketStop + 'static {
    type Addr: PacketAddr;
    /// The engine this capture belongs to, for records and logs.
    const MODE: EngineMode;
    const NAME: &'static str;
    /// Whether the relay has to see a diverted TCP connection come from the
    /// address the app was calling. A driver below the IP stack never sees what
    /// this machine sends to its own address, so the relay's replies must be
    /// addressed to the outside to be captured.
    const REFLECTS: bool;
    /// Block for the next IP packet.
    fn recv(&self, buf: &mut [u8], addr: &mut Self::Addr) -> Result<usize>;
    /// Send an IP packet; `recalc` when its checksums must be computed again.
    fn send(&self, packet: &mut [u8], addr: &mut Self::Addr, recalc: bool) -> Result<()>;

    /// Block for at least one packet. Packets lie back to back in `buf`, with
    /// one address each in `addrs`; the result is their total length.
    fn recv_batch(&self, buf: &mut [u8], addrs: &mut Vec<Self::Addr>) -> Result<usize> {
        let mut addr = Self::Addr::default();
        let len = self.recv(buf, &mut addr)?;
        addrs.clear();
        addrs.push(addr);
        Ok(len)
    }

    /// Send everything in `out` and empty it.
    fn flush(&self, out: &mut Outbox<Self::Addr>) {
        let mut at = 0;
        for (&(len, recalc), addr) in out.parts.iter().zip(&mut out.addrs) {
            let _ = self.send(&mut out.bytes[at..at + len], addr, recalc);
            at += len;
        }
        out.clear();
    }

    /// Fast-path batch send directly from the receive buffer with zero extra copy.
    /// Returns `false` if the driver does not support batch sends.
    fn send_batch_inplace(&self, _bytes: &[u8], _addrs: &[Self::Addr]) -> bool {
        false
    }
}
