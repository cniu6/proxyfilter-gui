//! One-shot checks behind the quick tools: a system DNS lookup and a bare TCP
//! connect. Each runs only when the user asks, sends no payload and keeps no
//! record. The caller owns the result, so nothing here outlives the task.
use super::UnifiedCore;
use crate::{i18n::runtime as tr, problem::Problem};
use anyhow::Result;
use proxyfilter_engine::LoopGuard;
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::net::{lookup_host, TcpSocket};
use tokio::task::JoinHandle;
use tokio::time::timeout;

/// Bound on one whole check, name lookup included.
const TIMEOUT: Duration = Duration::from_secs(5);
/// Addresses tried or listed for one name.
const MAX_ADDRESSES: usize = 16;

/// Addresses the system resolver returned, in its order and without repeats.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Resolved {
    pub ips: Vec<IpAddr>,
    pub ms: u32,
}

/// The address that accepted the connection and how long that took.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Reached {
    pub ip: IpAddr,
    pub ms: u32,
}

impl UnifiedCore {
    /// Ask the system resolver for `host` without connecting anywhere.
    pub(crate) fn resolve_host(
        &self,
        host: String,
    ) -> Result<JoinHandle<Result<Resolved, Problem>>> {
        let _gate = self.probe_gate()?;
        Ok(self.runtime().spawn(async move { resolve(&host).await }))
    }

    /// Open and close one TCP connection from this machine, not through a proxy.
    pub(crate) fn check_port(
        &self,
        host: String,
        port: u16,
    ) -> Result<JoinHandle<Result<Reached, Problem>>> {
        let _gate = self.probe_gate()?;
        let guard = Arc::clone(&self.loop_guard);
        Ok(self
            .runtime()
            .spawn(async move { reach(&host, port, &guard).await }))
    }
}

fn elapsed_ms(start: Instant) -> u32 {
    start.elapsed().as_millis().min(u128::from(u32::MAX)) as u32
}

async fn addresses(host: &str, port: u16) -> Result<Vec<SocketAddr>, Problem> {
    let failed = || Problem::new(tr::resolve, "PF1204");
    let mut out: Vec<SocketAddr> = Vec::new();
    for addr in lookup_host((host, port)).await.map_err(|_| failed())? {
        if out.len() < MAX_ADDRESSES && !out.contains(&addr) {
            out.push(addr);
        }
    }
    if out.is_empty() {
        return Err(failed());
    }
    Ok(out)
}

async fn resolve(host: &str) -> Result<Resolved, Problem> {
    let start = Instant::now();
    let found = timeout(TIMEOUT, addresses(host, 0))
        .await
        .map_err(|_| Problem::new(tr::resolve, "PF1204"))??;
    Ok(Resolved {
        ips: found.into_iter().map(|addr| addr.ip()).collect(),
        ms: elapsed_ms(start),
    })
}

/// Unlike a node probe this may target our own listener: checking that the
/// local proxy port is open is an ordinary use, and an empty connection cannot
/// loop.
async fn reach(host: &str, port: u16, guard: &LoopGuard) -> Result<Reached, Problem> {
    let timed_out = || Problem::new(tr::timeout, "PF1209");
    let deadline = Instant::now() + TIMEOUT;
    let targets = timeout(TIMEOUT, addresses(host, port))
        .await
        .map_err(|_| timed_out())??;
    let total = targets.len();
    let mut last = Problem::new(tr::refused, "PF1208");
    for (index, target) in targets.into_iter().enumerate() {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(timed_out());
        }
        let socket = if target.is_ipv4() {
            TcpSocket::new_v4()
        } else {
            TcpSocket::new_v6()
        }
        .map_err(|_| Problem::new(tr::socket, "PF1206"))?;
        guard
            .socket_guard(false)
            .protect(&socket, target)
            .map_err(|_| Problem::new(tr::bind, "PF1207"))?;
        // A dead first address must leave time for the ones after it.
        let share = left / (total - index) as u32;
        let start = Instant::now();
        match timeout(share, socket.connect(target)).await {
            Ok(Ok(_)) => {
                return Ok(Reached {
                    ip: target.ip(),
                    ms: elapsed_ms(start),
                })
            }
            Ok(Err(_)) => last = Problem::new(tr::refused, "PF1208"),
            Err(_) => last = timed_out(),
        }
    }
    Err(last)
}

#[cfg(test)]
mod tests {
    use super::{reach, resolve};
    use proxyfilter_engine::LoopGuard;
    use std::net::{IpAddr, Ipv4Addr};
    use tokio::net::TcpListener;

    #[tokio::test]
    async fn an_open_local_port_is_reached_and_a_closed_one_is_refused() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let guard = LoopGuard::new();
        let hit = reach("127.0.0.1", port, &guard).await.unwrap();
        assert_eq!(hit.ip, IpAddr::V4(Ipv4Addr::LOCALHOST));
        drop(listener);
        let miss = reach("127.0.0.1", port, &guard).await.unwrap_err();
        assert!(matches!(miss.code(), "PF1208" | "PF1209"));
    }

    #[tokio::test]
    async fn literal_addresses_resolve_to_themselves_once() {
        let found = resolve("127.0.0.1").await.unwrap();
        assert_eq!(found.ips, [IpAddr::V4(Ipv4Addr::LOCALHOST)]);
        assert_eq!(resolve("::1").await.unwrap().ips.len(), 1);
    }
}
