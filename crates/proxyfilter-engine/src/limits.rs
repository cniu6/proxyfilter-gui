//! One concurrency limit for every engine.
//!
//! The user picks how many flows an engine may relay at once. Each relayed
//! flow holds two sockets, so the open-file limit of this process caps the
//! number too; and TUN keeps 128 KiB of stack buffers per TCP flow, so it has
//! its own ceiling. When a limit is reached the new flow is refused and the
//! event is counted and logged, never silently dropped.

use crate::EngineContext;
use proxyfilter_core::{MemLogCategory, MemLogLevel, FLOW_LIMIT_RANGE, TUN_FLOW_CAP};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// Descriptors kept free for listeners, logs, lookups and the UI.
#[cfg(unix)]
const RESERVED_FILES: u64 = 256;

/// Raise this process's soft open-file limit as far as the system allows.
/// macOS starts GUI apps at 256 and many Linux sessions at 1024, which a few
/// hundred relayed connections exhaust. Returns `(before, after)`.
#[cfg(unix)]
pub fn raise_open_file_limit() -> Option<(u64, u64)> {
    let mut lim = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: getrlimit writes into the struct we own.
    if unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut lim) } != 0 {
        return None;
    }
    let before: u64 = lim.rlim_cur;
    let hard = if lim.rlim_max == libc::RLIM_INFINITY {
        1 << 20
    } else {
        lim.rlim_max
    };
    // macOS refuses values above kern.maxfilesperproc (OPEN_MAX is 10240), so
    // step down until one is accepted.
    for target in [hard, 1 << 20, 65_536, 10_240, 4_096] {
        if target > hard || target <= before {
            continue;
        }
        let want = libc::rlimit {
            rlim_cur: target,
            rlim_max: lim.rlim_max,
        };
        // SAFETY: setrlimit only reads the struct.
        if unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &want) } == 0 {
            return Some((before, target));
        }
    }
    Some((before, before))
}

/// Windows sockets are not bound by a per-process file limit.
#[cfg(not(unix))]
pub fn raise_open_file_limit() -> Option<(u64, u64)> {
    None
}

/// Flows the current open-file limit can carry, two sockets each.
fn file_budget() -> usize {
    #[cfg(unix)]
    {
        let mut lim = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        // SAFETY: getrlimit writes into the struct we own.
        if unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut lim) } == 0
            && lim.rlim_cur != libc::RLIM_INFINITY
        {
            let soft: u64 = lim.rlim_cur;
            return (soft.saturating_sub(RESERVED_FILES) / 2).max(32) as usize;
        }
    }
    usize::MAX
}

/// Concurrent flows (per protocol) one engine may relay right now.
pub(crate) fn flow_limit(ctx: &EngineContext) -> usize {
    let wanted = ctx
        .protection
        .load()
        .max_concurrent_flows
        .clamp(*FLOW_LIMIT_RANGE.start(), *FLOW_LIMIT_RANGE.end()) as usize;
    wanted.min(file_budget())
}

/// TUN's TCP limit, which also respects the stack-buffer ceiling.
pub(crate) fn tun_tcp_limit(ctx: &EngineContext) -> usize {
    flow_limit(ctx).min(TUN_FLOW_CAP as usize)
}

/// Count a refused flow and log it at most once every ten seconds.
pub(crate) fn note_limit_reached(ctx: &EngineContext, engine: &str, limit: usize) {
    ctx.loop_guard.count_flow_limit_hit();
    static LAST_LOG_SECS: AtomicU64 = AtomicU64::new(0);
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let last = LAST_LOG_SECS.load(Ordering::Relaxed);
    if now >= last + 10
        && LAST_LOG_SECS
            .compare_exchange(last, now, Ordering::Relaxed, Ordering::Relaxed)
            .is_ok()
    {
        ctx.telemetry.mem_logs().push(
            MemLogLevel::Warn,
            MemLogCategory::Error,
            engine,
            format!("{engine}: {limit} concurrent flows reached, new flows refused"),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use arc_swap::ArcSwap;
    use proxyfilter_core::{AdvancedProtectionConfig, DnsAndLeakConfig, RuleAction, RuleEngine};
    use std::sync::Arc;

    fn ctx(limit: u32) -> EngineContext {
        let protection = AdvancedProtectionConfig {
            max_concurrent_flows: limit,
            ..Default::default()
        };
        EngineContext {
            rules: Arc::new(RuleEngine::new(vec![], vec![], RuleAction::Direct)),
            telemetry: Arc::new(proxyfilter_core::TelemetryStore::new()),
            loop_guard: Arc::new(crate::LoopGuard::new()),
            dns_cfg: Arc::new(ArcSwap::from_pointee(DnsAndLeakConfig::default())),
            protection: Arc::new(ArcSwap::from_pointee(protection)),
            mixed_listen_addr: "127.0.0.1:0".into(),
            tun_name: String::new(),
            tun_mtu: 1500,
            tun_ipv6: false,
            port: None,
        }
    }

    #[test]
    fn limit_follows_setting_file_budget_and_tun_cap() {
        raise_open_file_limit();
        let budget = file_budget();
        assert_eq!(flow_limit(&ctx(300)), 300.min(budget));
        // Out-of-range values from an old or hand-edited file are clamped.
        assert_eq!(flow_limit(&ctx(1)), 256.min(budget));
        assert!(flow_limit(&ctx(u32::MAX)) <= 65_536);
        assert!(tun_tcp_limit(&ctx(65_536)) <= TUN_FLOW_CAP as usize);
    }

    #[test]
    fn refusals_are_counted_and_logged_once_per_interval() {
        let c = ctx(300);
        note_limit_reached(&c, "TUN", 300);
        note_limit_reached(&c, "TUN", 300);
        assert_eq!(c.loop_guard.diagnostics().flow_limit_hits, 2);
    }

    #[cfg(unix)]
    #[test]
    fn open_file_limit_never_goes_down() {
        let (before, after) = raise_open_file_limit().unwrap();
        assert!(after >= before);
    }
}
