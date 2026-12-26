//! Who may use the web console.
//!
//! The console controls the proxy, so every caller signs in with the token,
//! on this machine too: any other program or web page here can reach a local
//! port. Browsers are kept from being used against the user by checking the
//! `Host` they ask for (DNS rebinding) and by a cookie plus a custom header
//! that another site cannot send.

use parking_lot::Mutex;
use std::collections::HashMap;
use std::net::IpAddr;
use std::time::{Duration, Instant};

const MAX_SESSIONS: usize = 32;
const FAILURES_BEFORE_WAIT: u32 = 5;
const WAIT: Duration = Duration::from_secs(60);
/// Addresses remembered for their failures.
const MAX_TRACKED: usize = 256;

/// 256 random bits as hexadecimal.
pub(crate) fn random_secret() -> std::io::Result<String> {
    let mut bytes = [0u8; 32];
    getrandom::getrandom(&mut bytes).map_err(|error| std::io::Error::other(error.to_string()))?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

/// Takes the same time wherever the first difference is.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len()
        && a.bytes()
            .zip(b.bytes())
            .fold(0u8, |diff, (x, y)| diff | (x ^ y))
            == 0
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Refused {
    Wrong,
    /// Too many wrong tries from this address; seconds left.
    Wait(u64),
}

/// Signed-in browsers and recent wrong tries. Outlives a listener restart.
#[derive(Default)]
pub(crate) struct Sessions {
    inner: Mutex<Inner>,
}

#[derive(Default)]
struct Inner {
    token: String,
    /// Oldest first.
    sessions: Vec<String>,
    failures: HashMap<IpAddr, (u32, Instant)>,
}

impl Sessions {
    /// Set the token browsers sign in with. A new one signs everybody out.
    pub(crate) fn set_token(&self, token: &str) {
        let mut inner = self.inner.lock();
        if inner.token != token {
            inner.token = token.to_owned();
            inner.sessions.clear();
        }
    }

    pub(crate) fn login(&self, peer: IpAddr, token: &str, now: Instant) -> Result<String, Refused> {
        let mut inner = self.inner.lock();
        if let Some((count, last)) = inner.failures.get(&peer).copied() {
            let since = now.saturating_duration_since(last);
            if since >= WAIT {
                inner.failures.remove(&peer);
            } else if count >= FAILURES_BEFORE_WAIT {
                return Err(Refused::Wait((WAIT - since).as_secs().max(1)));
            }
        }
        if inner.token.is_empty() || !same(&inner.token, token) {
            if inner.failures.len() >= MAX_TRACKED {
                inner
                    .failures
                    .retain(|_, (_, last)| now.saturating_duration_since(*last) < WAIT);
            }
            if inner.failures.len() < MAX_TRACKED || inner.failures.contains_key(&peer) {
                let entry = inner.failures.entry(peer).or_insert((0, now));
                *entry = (entry.0 + 1, now);
            }
            return Err(Refused::Wrong);
        }
        let session = random_secret().map_err(|_| Refused::Wrong)?;
        inner.failures.remove(&peer);
        if inner.sessions.len() >= MAX_SESSIONS {
            inner.sessions.remove(0);
        }
        inner.sessions.push(session.clone());
        Ok(session)
    }

    pub(crate) fn valid(&self, session: &str) -> bool {
        self.inner
            .lock()
            .sessions
            .iter()
            .any(|known| same(known, session))
    }

    pub(crate) fn logout(&self, session: &str) {
        self.inner
            .lock()
            .sessions
            .retain(|known| !same(known, session));
    }
}

/// Whether a `Host` header names this machine in a way an outside domain
/// cannot be made to: an address, `localhost`, a bare or `.local` host name.
pub(crate) fn host_allowed(host: &str) -> bool {
    let name = if let Some(rest) = host.strip_prefix('[') {
        match rest.split_once(']') {
            Some((ip, port)) if port.is_empty() || port_suffix(port) => {
                return ip.parse::<std::net::Ipv6Addr>().is_ok();
            }
            _ => return false,
        }
    } else {
        match host.split_once(':') {
            Some((name, port)) if port.parse::<u16>().is_ok() => name,
            Some(_) => return false,
            None => host,
        }
    };
    let name = name.trim_end_matches('.').to_ascii_lowercase();
    if name.is_empty() {
        return false;
    }
    name.parse::<std::net::Ipv4Addr>().is_ok()
        || name == "localhost"
        || !name.contains('.')
        || name.ends_with(".local")
}

fn port_suffix(text: &str) -> bool {
    text.strip_prefix(':')
        .is_some_and(|port| port.parse::<u16>().is_ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    const PEER: IpAddr = IpAddr::V4(std::net::Ipv4Addr::LOCALHOST);

    #[test]
    fn only_the_token_signs_in_and_changing_it_signs_out() {
        let sessions = Sessions::default();
        let now = Instant::now();
        assert_eq!(sessions.login(PEER, "", now), Err(Refused::Wrong));
        sessions.set_token("right");
        assert_eq!(sessions.login(PEER, "wrong", now), Err(Refused::Wrong));
        let session = sessions.login(PEER, "right", now).unwrap();
        assert!(sessions.valid(&session));
        sessions.set_token("right");
        assert!(sessions.valid(&session), "the same token keeps sessions");
        sessions.set_token("other");
        assert!(!sessions.valid(&session));
    }

    #[test]
    fn repeated_wrong_tries_have_to_wait() {
        let sessions = Sessions::default();
        sessions.set_token("right");
        let start = Instant::now();
        for _ in 0..FAILURES_BEFORE_WAIT {
            assert_eq!(sessions.login(PEER, "no", start), Err(Refused::Wrong));
        }
        assert!(matches!(
            sessions.login(PEER, "right", start),
            Err(Refused::Wait(_))
        ));
        let elsewhere = IpAddr::V4(std::net::Ipv4Addr::new(192, 0, 2, 1));
        assert!(sessions.login(elsewhere, "right", start).is_ok());
        assert!(sessions.login(PEER, "right", start + WAIT).is_ok());
    }

    #[test]
    fn a_session_can_be_ended() {
        let sessions = Sessions::default();
        sessions.set_token("right");
        let session = sessions.login(PEER, "right", Instant::now()).unwrap();
        sessions.logout(&session);
        assert!(!sessions.valid(&session));
        assert!(!sessions.valid(""));
    }

    #[test]
    fn outside_domain_names_are_refused() {
        for host in [
            "127.0.0.1:8815",
            "192.168.1.5",
            "[::1]:8815",
            "[fd00::1]",
            "localhost:8815",
            "my-pc:8815",
            "my-pc.local",
        ] {
            assert!(host_allowed(host), "{host}");
        }
        for host in [
            "",
            "evil.example:8815",
            "127.0.0.1.nip.io",
            "[evil]:8815",
            "[::1]x",
            "a:b:c",
        ] {
            assert!(!host_allowed(host), "{host}");
        }
    }

    #[test]
    fn secrets_are_long_and_differ() {
        let first = random_secret().unwrap();
        assert_eq!(first.len(), 64);
        assert_ne!(first, random_secret().unwrap());
    }
}
