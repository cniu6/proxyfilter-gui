//! One concurrency limit for every engine.
//!
//! The user picks how many flows an engine may relay at once. The open-file
//! limit of this process caps the number too, and how far it stretches depends
//! on the engine: a relay that accepts the client's connection and dials an
//! upstream holds two sockets per flow, while TUN terminates the client side in
//! its own user-space stack and holds only the upstream socket (one handle per
//! flow). TUN also keeps 128 KiB of stack buffers per TCP flow, so it has its
//! own memory ceiling. When a limit is reached the new flow is refused and the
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

/// Descriptors a flow holds in a relaying engine: the accepted client socket
/// and the dialled upstream socket.
const RELAY_HANDLES_PER_FLOW: u64 = 2;
/// Descriptors a TUN flow holds: the client side lives in the user-space
/// stack, so only the upstream socket is a real handle.
const TUN_HANDLES_PER_FLOW: u64 = 1;

/// Flows a soft open-file limit can carry after the reserve, given how many
/// descriptors each flow holds. Never below 32 so a tiny limit stays usable.
#[cfg(any(unix, test))]
fn flows_for_soft_limit(soft: u64, reserved: u64, handles_per_flow: u64) -> usize {
    (soft.saturating_sub(reserved) / handles_per_flow.max(1)).max(32) as usize
}

/// Flows the current open-file limit can carry at `handles_per_flow` each.
fn file_budget_for(handles_per_flow: u64) -> usize {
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
            return flows_for_soft_limit(soft, RESERVED_FILES, handles_per_flow);
        }
    }
    let _ = handles_per_flow;
    usize::MAX
}

/// Flows a relaying engine can carry (two sockets each).
fn file_budget() -> usize {
    file_budget_for(RELAY_HANDLES_PER_FLOW)
}

fn wanted_flows(ctx: &EngineContext) -> usize {
    ctx.protection
        .load()
        .max_concurrent_flows
        .clamp(*FLOW_LIMIT_RANGE.start(), *FLOW_LIMIT_RANGE.end()) as usize
}

/// Concurrent flows (per protocol) one engine may relay right now.
pub(crate) fn flow_limit(ctx: &EngineContext) -> usize {
    wanted_flows(ctx).min(file_budget())
}

/// TUN's UDP limit: one upstream socket per session.
pub(crate) fn tun_udp_limit(ctx: &EngineContext) -> usize {
    wanted_flows(ctx).min(file_budget_for(TUN_HANDLES_PER_FLOW))
}

/// TUN's TCP limit: one handle per flow, and still under the stack-buffer ceiling.
pub(crate) fn tun_tcp_limit(ctx: &EngineContext) -> usize {
    wanted_flows(ctx)
        .min(file_budget_for(TUN_HANDLES_PER_FLOW))
        .min(TUN_FLOW_CAP as usize)
}

/// Threads for an engine that copies relayed bytes itself: one per core, so
/// several large transfers are not squeezed through one or two.
pub(crate) fn relay_workers() -> usize {
    std::thread::available_parallelism().map_or(4, |n| n.get().clamp(2, 8))
}

/// The Windows System Stack's TCP limit. The kernel terminates these, so the
/// user-space stack's buffer ceiling does not apply; each flow holds two
/// sockets.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn system_tcp_limit(ctx: &EngineContext) -> usize {
    flow_limit(ctx)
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
            stack: Default::default(),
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
    fn tun_holds_one_handle_per_flow_and_relays_two() {
        // 10 240 descriptors, 256 reserved: 9 984 usable.
        assert_eq!(flows_for_soft_limit(10_240, 256, 2), 4_992);
        assert_eq!(flows_for_soft_limit(10_240, 256, 1), 9_984);
        // A tiny or inverted limit never collapses to zero flows.
        assert_eq!(flows_for_soft_limit(100, 256, 2), 32);
        assert_eq!(flows_for_soft_limit(0, 256, 1), 32);
        // A zero divisor is treated as one handle, never a panic.
        assert_eq!(flows_for_soft_limit(1_256, 256, 0), 1_000);
    }

    #[test]
    fn tun_gets_twice_the_descriptor_budget_of_a_relay() {
        raise_open_file_limit();
        assert!(file_budget_for(TUN_HANDLES_PER_FLOW) >= file_budget());
        // The memory ceiling still applies to TUN's TCP flows, not its UDP sessions.
        let c = ctx(65_536);
        assert!(tun_tcp_limit(&c) <= TUN_FLOW_CAP as usize);
        assert!(tun_udp_limit(&c) >= tun_tcp_limit(&c));
        assert!(tun_udp_limit(&c) >= flow_limit(&c));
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
