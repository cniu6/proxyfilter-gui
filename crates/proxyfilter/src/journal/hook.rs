use super::{Journal, Kind, Shared};
use std::sync::{atomic::Ordering, Arc};

impl Journal {
    /// Install from the real main path only. Do not chain to the default hook:
    /// panic payloads, file paths and backtraces must not reach the console.
    pub(crate) fn install_panic_hook(self: &Arc<Self>) {
        // Never retain the core, its directory lock or a join handle in a
        // process-global callback. In particular, a worker panic must not join itself.
        let weak = Arc::downgrade(&self.inner);
        std::panic::set_hook(Box::new(move |_| {
            if let Some(inner) = weak.upgrade() {
                inner.crash();
            }
        }));
    }
}

impl Shared {
    pub(super) fn crash(&self) {
        // Skip a concurrent or nested attempt. No application locks, tracing,
        // channel waits, panic formatting or writes to the ordinary event file.
        let Some(_guard) = self.panic_write.try_lock() else {
            return;
        };
        if !self.closed.load(Ordering::Acquire) {
            let _ = self.append(Kind::Panic, "PF9000");
        }
    }
}
