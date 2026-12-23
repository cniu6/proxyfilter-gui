//! Mixed and diagnostic sockets get the same mark or physical exit as the
//! upstream sockets of the running TUN or nftables engine.
//! An explicit NIC keeps precedence. Linux marks coexist with device binding.
use super::LoopGuard;
use crate::tun::device::OutboundGuard;
use std::sync::Arc;

/// The guard in force and which engine start set it.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Current {
    guard: OutboundGuard,
    owner: u64,
}

pub(crate) struct Capture(Arc<LoopGuard>, u64);
impl Drop for Capture {
    fn drop(&mut self) {
        let mut current = self.0.capture.write();
        // An engine that has already taken over keeps its own. TUN and nftables
        // use the same mark, so the guard itself does not tell them apart.
        if current.owner == self.1 {
            current.guard = OutboundGuard::None;
        }
    }
}

impl LoopGuard {
    pub(crate) fn capture(self: &Arc<Self>, guard: OutboundGuard) -> Capture {
        let mut current = self.capture.write();
        current.guard = guard;
        current.owner += 1;
        Capture(self.clone(), current.owner)
    }

    /// Return the policy for this socket, taking any successful explicit
    /// interface binding into account. The lock never spans an OS call.
    pub fn socket_guard(&self, bound: bool) -> OutboundGuard {
        let policy = self.capture.read().guard;
        if bound && !policy.applies_with_explicit_nic() {
            OutboundGuard::None
        } else {
            policy
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn independent_sockets_follow_the_worker_lifetime_and_keep_explicit_nics() {
        let guard = Arc::new(LoopGuard::new());
        let win = OutboundGuard::WindowsUnicastIf { v4: 1, v6: Some(2) };
        let active = guard.capture(win);
        assert_eq!(guard.socket_guard(false), win);
        assert_eq!(guard.socket_guard(true), OutboundGuard::None);
        drop(active);
        assert_eq!(guard.socket_guard(false), OutboundGuard::None);
        let linux = OutboundGuard::FwMark(0x1898);
        let _active = guard.capture(linux);
        assert_eq!(guard.socket_guard(true), linux);
    }

    #[test]
    fn a_late_stop_leaves_the_next_engine_alone() {
        let guard = Arc::new(LoopGuard::new());
        let old = guard.capture(OutboundGuard::FwMark(1));
        // TUN and nftables share one mark.
        let new = guard.capture(OutboundGuard::FwMark(1));
        drop(old);
        assert_eq!(guard.socket_guard(false), OutboundGuard::FwMark(1));
        drop(new);
        assert_eq!(guard.socket_guard(false), OutboundGuard::None);
    }
}
