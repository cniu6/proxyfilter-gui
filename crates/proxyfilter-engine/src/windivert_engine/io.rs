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
}

/// Stops a capture and wakes its blocked `recv`.
pub(crate) trait PacketStop: Send + Sync {
    fn shutdown(&self);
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
}
