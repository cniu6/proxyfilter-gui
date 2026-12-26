//! Several adapters behind one binding: the order a new flow tries them, and
//! skipping one that is up but cannot get through.
use super::{bind_tcp_interface, bind_tcp_interface_or_fallback};
use anyhow::Result;
use proxyfilter_core::{nic_members, nic_strategy, NicMissingPolicy, NicStrategy};
use std::collections::hash_map::RandomState;
use std::collections::HashMap;
use std::hash::BuildHasher;
use std::io;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};
use tokio::net::{TcpSocket, TcpStream};

/// How long one adapter usually gets before the next one is tried.
pub const MEMBER_TIMEOUT: Duration = Duration::from_secs(4);
/// How long an adapter that could not get through is tried last.
const DOWN_FOR: Duration = Duration::from_secs(60);

/// Advances once per new flow of a shared set.
static TURN: AtomicUsize = AtomicUsize::new(0);
static DOWN: OnceLock<Mutex<HashMap<String, Instant>>> = OnceLock::new();
static SEED: OnceLock<RandomState> = OnceLock::new();

fn down() -> std::sync::MutexGuard<'static, HashMap<String, Instant>> {
    DOWN.get_or_init(Default::default)
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
}

/// Adapters that could not reach a destination another one reached are tried
/// last for a while; the one that got through is trusted again.
fn record(reached: &str, failed: &[&str]) {
    let mut down = down();
    down.remove(reached);
    let until = Instant::now() + DOWN_FOR;
    for member in failed {
        down.insert((*member).to_owned(), until);
    }
}

fn order(
    members: Vec<&str>,
    strategy: Option<NicStrategy>,
    turn: usize,
    is_down: impl Fn(&str) -> bool,
) -> Vec<&str> {
    let (mut up, last): (Vec<_>, Vec<_>) = members.into_iter().partition(|m| !is_down(m));
    match strategy {
        Some(NicStrategy::Balance) if !up.is_empty() => {
            let by = turn % up.len();
            up.rotate_left(by);
        }
        Some(NicStrategy::Random) => {
            let seed = SEED.get_or_init(RandomState::new);
            for at in (1..up.len()).rev() {
                let with = seed.hash_one((turn, at)) % (at as u64 + 1);
                up.swap(at, with as usize);
            }
        }
        _ => {}
    }
    up.extend(last);
    up
}

/// The members of `id` in the order one new flow should try them.
pub(super) fn attempts(id: &str) -> Vec<&str> {
    let strategy = nic_strategy(id);
    if strategy.is_none() {
        return nic_members(id);
    }
    let turn = TURN.fetch_add(1, Ordering::Relaxed);
    let now = Instant::now();
    let down = down();
    order(nic_members(id), strategy, turn, |m| {
        down.get(m).is_some_and(|until| *until > now)
    })
}

fn socket_for(target: SocketAddr) -> io::Result<TcpSocket> {
    if target.is_ipv4() {
        TcpSocket::new_v4()
    } else {
        TcpSocket::new_v6()
    }
}

/// Connect to `target` leaving by `id`. With a set, an adapter that cannot get
/// through within `each` hands the connection to the next one. `prepare` runs
/// on each socket before it connects, told whether an adapter was bound.
///
/// The outer error means no socket could be set up; the inner result is the
/// connect itself.
pub async fn connect_tcp_interface(
    target: SocketAddr,
    id: &str,
    policy: NicMissingPolicy,
    each: Duration,
    prepare: impl Fn(&TcpSocket, bool) -> Result<()>,
) -> Result<io::Result<TcpStream>> {
    if nic_strategy(id).is_some() {
        let members = attempts(id);
        let (mut failed, mut error) = (Vec::new(), None);
        for (index, member) in members.iter().enumerate() {
            let socket = socket_for(target)?;
            if bind_tcp_interface(&socket, target, member).await.is_err() {
                continue;
            }
            prepare(&socket, true)?;
            let connect = socket.connect(target);
            // The last one keeps whatever time the caller allows.
            let result = if index + 1 < members.len() {
                tokio::time::timeout(each, connect)
                    .await
                    .unwrap_or_else(|_| Err(io::ErrorKind::TimedOut.into()))
            } else {
                connect.await
            };
            match result {
                Ok(stream) => {
                    record(member, &failed);
                    return Ok(Ok(stream));
                }
                // The destination answered, so the adapter works; still demote any earlier
                // members that failed before reaching this adapter.
                Err(err) if err.kind() == io::ErrorKind::ConnectionRefused => {
                    record(member, &failed);
                    return Ok(Err(err));
                }
                Err(err) => {
                    failed.push(*member);
                    error = Some(err);
                }
            }
        }
        if let Some(error) = error {
            return Ok(Err(error));
        }
    }
    // One adapter, or a set with none usable: the rule's own policy applies.
    let socket = socket_for(target)?;
    let bound = bind_tcp_interface_or_fallback(&socket, target, id, policy).await?;
    prepare(&socket, bound)?;
    Ok(socket.connect(target).await)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn priority_keeps_the_order_and_leaves_a_dead_adapter_for_last() {
        let all = || vec!["a", "b", "c"];
        let strategy = Some(NicStrategy::Failover);
        assert_eq!(order(all(), strategy, 5, |_| false), ["a", "b", "c"]);
        assert_eq!(order(all(), strategy, 5, |m| m == "a"), ["b", "c", "a"]);
    }

    #[test]
    fn balance_takes_turns_among_the_working_ones() {
        let all = || vec!["a", "b", "c"];
        let strategy = Some(NicStrategy::Balance);
        let first: Vec<_> = (0..4)
            .map(|turn| order(all(), strategy, turn, |m| m == "b")[0])
            .collect();
        assert_eq!(first, ["a", "c", "a", "c"]);
    }

    #[test]
    fn random_uses_every_working_adapter() {
        let strategy = Some(NicStrategy::Random);
        let mut seen = std::collections::HashSet::new();
        for turn in 0..200 {
            let order = order(vec!["a", "b", "c"], strategy, turn, |m| m == "c");
            assert_eq!(order.len(), 3);
            assert_eq!(order[2], "c");
            seen.insert(order[0]);
        }
        assert_eq!(seen.len(), 2);
    }
}
