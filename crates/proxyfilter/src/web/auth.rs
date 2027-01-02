//! Who may use the web console.
//!
//! Every address of the console starts with a secret entry path; a request
//! without it gets no answer at all. Past it, every caller signs in, on this
//! machine too: any other program or web page here can reach a local port.
//!
//! A browser on another device signs in with the password the user chose. This
//! computer may also use the token in `web.json`, either as it is or as a
//! one-time ticket made from it, which is what the program puts in the links it
//! opens: a command line that other accounts can read then holds nothing that
//! still works. A browser here that goes through a proxy looks like another
//! device; a ticket shows that the program opened it, so it is trusted as this
//! computer's from then on.
//!
//! Browsers are kept from being used against the user by checking the `Host`
//! they ask for (DNS rebinding) and by a cookie plus a custom header that
//! another site cannot send.

use parking_lot::Mutex;
use sha2::{Digest, Sha256};
use std::collections::{HashMap, VecDeque};
use std::net::IpAddr;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const MAX_SESSIONS: usize = 32;
const FAILURES_BEFORE_WAIT: u32 = 5;
const WAIT: Duration = Duration::from_secs(60);
/// Addresses remembered for their failures.
const MAX_TRACKED: usize = 256;
/// Wrong passwords from all addresses together before everyone waits, so that
/// guessing from many addresses is no faster.
const ALL_FAILURES_BEFORE_WAIT: usize = 30;
const ALL_WINDOW: Duration = Duration::from_secs(600);
/// How long a one-time ticket waits for its browser to start.
const TICKET_LIFE: Duration = Duration::from_secs(120);

/// 256 random bits as hexadecimal.
pub(crate) fn random_secret() -> std::io::Result<String> {
    let mut bytes = [0u8; 32];
    getrandom::getrandom(&mut bytes).map_err(|error| std::io::Error::other(error.to_string()))?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

/// Takes the same time wherever the first difference is.
pub(crate) fn same(a: &str, b: &str) -> bool {
    a.len() == b.len()
        && a.bytes()
            .zip(b.bytes())
            .fold(0u8, |diff, (x, y)| diff | (x ^ y))
            == 0
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// HMAC-SHA-256.
fn hmac(key: &[u8], message: &[u8]) -> [u8; 32] {
    let mut block = [0u8; 64];
    if key.len() > block.len() {
        block[..32].copy_from_slice(&Sha256::digest(key));
    } else {
        block[..key.len()].copy_from_slice(key);
    }
    let inner = Sha256::new()
        .chain_update(block.map(|byte| byte ^ 0x36))
        .chain_update(message)
        .finalize();
    Sha256::new()
        .chain_update(block.map(|byte| byte ^ 0x5c))
        .chain_update(inner)
        .finalize()
        .into()
}

fn unix_seconds(now: SystemTime) -> u64 {
    now.duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
}

/// A sign-in good for one use within two minutes, made from the token.
#[cfg_attr(not(any(feature = "desktop", feature = "web-shell")), allow(dead_code))]
pub(crate) fn ticket(token: &str, now: SystemTime) -> std::io::Result<String> {
    let expires = unix_seconds(now) + TICKET_LIFE.as_secs();
    let body = format!("t1.{expires}.{}", &random_secret()?[..16]);
    let mac = hex(&hmac(token.as_bytes(), body.as_bytes()));
    Ok(format!("{body}.{mac}"))
}

/// The expiry of a ticket made from `token` that is still good at `now`.
fn ticket_expiry(token: &str, ticket: &str, now: SystemTime) -> Option<u64> {
    let (body, mac) = ticket.rsplit_once('.')?;
    let expires: u64 = body.strip_prefix("t1.")?.split_once('.')?.0.parse().ok()?;
    let now = unix_seconds(now);
    let good = same(&hex(&hmac(token.as_bytes(), body.as_bytes())), mac)
        && expires >= now
        && expires <= now + TICKET_LIFE.as_secs();
    good.then_some(expires)
}

/// What opens the console, as saved.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct Access {
    pub token: String,
    /// Hash of the user's password, or empty.
    pub password: String,
    pub entry: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Refused {
    Wrong,
    /// Too many wrong tries; seconds left.
    Wait(u64),
}

/// A signed-in browser.
struct Session {
    id: String,
    /// The program on this computer opened it, or it knew the token.
    opened_here: bool,
}

/// Signed-in browsers and recent wrong tries. Outlives a listener restart.
#[derive(Default)]
pub(crate) struct Sessions {
    inner: Mutex<Inner>,
}

#[derive(Default)]
struct Inner {
    access: Access,
    /// Oldest first.
    sessions: Vec<Session>,
    failures: HashMap<IpAddr, (u32, Instant)>,
    /// Every password try not yet proven right, oldest first: `(id, at)`.
    tries: VecDeque<(u64, Instant)>,
    next_try_id: u64,
    /// Tickets already spent, with their expiry.
    spent: HashMap<String, u64>,
}

/// One machine for counting wrong tries: an IPv4 address, or an IPv6 /64,
/// which a single host can pick addresses from at will.
pub(super) fn source(peer: IpAddr) -> IpAddr {
    match peer.to_canonical() {
        IpAddr::V6(v6) => {
            let mut parts = v6.segments();
            parts[4..].fill(0);
            IpAddr::V6(parts.into())
        }
        v4 => v4,
    }
}

impl Inner {
    /// Count a password try, unless there have been too many. It is counted
    /// before the slow check, so that tries sent all at once are counted too.
    fn count_try(&mut self, peer: IpAddr, now: Instant) -> Result<u64, Refused> {
        let left = |since: Instant, window: Duration| {
            Refused::Wait(
                (window - now.saturating_duration_since(since))
                    .as_secs()
                    .max(1),
            )
        };
        while self
            .tries
            .front()
            .is_some_and(|(_, at)| now.saturating_duration_since(*at) >= ALL_WINDOW)
        {
            self.tries.pop_front();
        }
        if self.tries.len() >= ALL_FAILURES_BEFORE_WAIT {
            return Err(left(self.tries[0].1, ALL_WINDOW));
        }
        if let Some((count, last)) = self.failures.get(&peer).copied() {
            if now.saturating_duration_since(last) >= WAIT {
                self.failures.remove(&peer);
            } else if count >= FAILURES_BEFORE_WAIT {
                return Err(left(last, WAIT));
            }
        }
        if self.failures.len() >= MAX_TRACKED {
            self.failures
                .retain(|_, (_, last)| now.saturating_duration_since(*last) < WAIT);
        }
        if self.failures.len() < MAX_TRACKED || self.failures.contains_key(&peer) {
            let entry = self.failures.entry(peer).or_insert((0, now));
            *entry = (entry.0 + 1, now);
        }
        let id = self.next_try_id;
        self.next_try_id = self.next_try_id.wrapping_add(1);
        self.tries.push_back((id, now));
        Ok(id)
    }

    /// The try was right after all.
    fn forgive(&mut self, peer: IpAddr, id: u64) {
        self.failures.remove(&peer);
        if let Some(pos) = self.tries.iter().position(|(try_id, _)| *try_id == id) {
            self.tries.remove(pos);
        }
    }

    fn admit(&mut self, opened_here: bool) -> Result<String, Refused> {
        let id = random_secret().map_err(|_| Refused::Wrong)?;
        if self.sessions.len() >= MAX_SESSIONS {
            self.sessions.remove(0);
        }
        self.sessions.push(Session {
            id: id.clone(),
            opened_here,
        });
        Ok(id)
    }

    fn by_token(&self, secret: &str) -> bool {
        !self.access.token.is_empty() && same(&self.access.token, secret)
    }

    /// Whether `secret` is an unspent ticket made from the token.
    fn by_ticket(&mut self, secret: &str, now: SystemTime) -> bool {
        if self.access.token.is_empty() {
            return false;
        }
        let Some(expires) = ticket_expiry(&self.access.token, secret, now) else {
            return false;
        };
        let now = unix_seconds(now);
        self.spent.retain(|_, until| *until >= now);
        self.spent.insert(secret.to_owned(), expires).is_none()
    }
}

impl Sessions {
    /// Set what opens the console. A change signs everybody out.
    pub(crate) fn set_access(&self, access: Access) {
        let mut inner = self.inner.lock();
        if inner.access != access {
            inner.access = access;
            inner.sessions.clear();
        }
    }

    /// The secret first part of every address, empty until one is set.
    pub(crate) fn entry(&self) -> String {
        self.inner.lock().access.entry.clone()
    }

    pub(crate) fn password_set(&self) -> bool {
        !self.inner.lock().access.password.is_empty()
    }

    /// Sign in with the password, or from this computer with the token or a
    /// ticket; a ticket also works through a proxy on this computer. Checking a password takes a while: call it off the web thread.
    pub(crate) fn login(
        &self,
        peer: IpAddr,
        secret: &str,
        now: Instant,
    ) -> Result<String, Refused> {
        let direct = peer.to_canonical().is_loopback();
        // What `origin::of` makes of a proxy on this computer.
        let relayed = peer.is_unspecified();
        {
            let mut inner = self.inner.lock();
            // Neither can be guessed, so wrong passwords never lock them out.
            if (direct && inner.by_token(secret))
                || ((direct || relayed) && inner.by_ticket(secret, SystemTime::now()))
            {
                return inner.admit(true);
            }
        }
        let hash = self.check_password(peer, secret, now)?;
        let mut inner = self.inner.lock();
        // The password may have been changed while this one was checked.
        if inner.access.password != hash {
            return Err(Refused::Wrong);
        }
        inner.admit(false)
    }

    /// The stored hash `password` matches, counting wrong tries against `peer`.
    pub(crate) fn check_password(
        &self,
        peer: IpAddr,
        password: &str,
        now: Instant,
    ) -> Result<String, Refused> {
        let peer = source(peer);
        let (try_id, hash) = {
            let mut inner = self.inner.lock();
            let try_id = inner.count_try(peer, now)?;
            (try_id, inner.access.password.clone())
        };
        if hash.is_empty()
            || password.len() > crate::web::types::MAX_PASSWORD_BYTES
            || !proxyfilter_core::password::verify_password(password, &hash)
        {
            return Err(Refused::Wrong);
        }
        self.inner.lock().forgive(peer, try_id);
        Ok(hash)
    }

    /// Whether the signed-in browser `session` was opened by the program on
    /// this computer; `None` when nobody is signed in with it.
    pub(crate) fn opened_here(&self, session: &str) -> Option<bool> {
        self.inner
            .lock()
            .sessions
            .iter()
            .find(|known| same(&known.id, session))
            .map(|known| known.opened_here)
    }

    pub(crate) fn logout(&self, session: &str) {
        self.inner
            .lock()
            .sessions
            .retain(|known| !same(&known.id, session));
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
    use crate::web::made_up;

    const PEER: IpAddr = IpAddr::V4(std::net::Ipv4Addr::LOCALHOST);
    const AWAY: IpAddr = IpAddr::V4(std::net::Ipv4Addr::new(192, 0, 2, 1));

    fn access(token: &str, password: &str) -> Access {
        Access {
            token: token.into(),
            password: if password.is_empty() {
                String::new()
            } else {
                proxyfilter_core::password::hash_password(password).unwrap()
            },
            entry: "entry-path".into(),
        }
    }

    fn signed_in(sessions: &Sessions, session: &str) -> bool {
        sessions.opened_here(session).is_some()
    }

    #[test]
    fn the_token_works_only_from_this_computer() {
        let sessions = Sessions::default();
        let now = Instant::now();
        let (token, wrong, none) = (made_up(), made_up(), String::new());
        assert_eq!(sessions.login(PEER, &none, now), Err(Refused::Wrong));
        sessions.set_access(access(&token, &none));
        assert_eq!(sessions.login(PEER, &wrong, now), Err(Refused::Wrong));
        assert_eq!(sessions.login(AWAY, &token, now), Err(Refused::Wrong));
        let mapped = "::ffff:127.0.0.1".parse().unwrap();
        assert!(sessions.login(mapped, &token, now).is_ok());
        let session = sessions.login(PEER, &token, now).unwrap();
        assert!(signed_in(&sessions, &session));
    }

    #[test]
    fn the_password_works_from_anywhere_and_a_change_signs_out() {
        let sessions = Sessions::default();
        let now = Instant::now();
        let (token, password, other) = (made_up(), made_up(), made_up());
        let chosen = access(&token, &password);
        sessions.set_access(chosen.clone());
        let short = &password[..password.len() - 1];
        assert_eq!(sessions.login(AWAY, short, now), Err(Refused::Wrong));
        let session = sessions.login(AWAY, &password, now).unwrap();
        assert!(sessions.login(PEER, &password, now).is_ok());
        sessions.set_access(chosen);
        assert!(signed_in(&sessions, &session), "nothing changed");
        sessions.set_access(access(&token, &other));
        assert!(!signed_in(&sessions, &session));
        assert_eq!(sessions.login(AWAY, &password, now), Err(Refused::Wrong));
    }

    #[test]
    fn a_ticket_signs_in_once_and_runs_out() {
        let sessions = Sessions::default();
        let now = Instant::now();
        let none = String::new();
        sessions.set_access(access("token", &none));
        let made = ticket("token", SystemTime::now()).unwrap();
        assert!(!made.contains("token"));
        assert_eq!(sessions.login(AWAY, &made, now), Err(Refused::Wrong));
        assert!(sessions.login(PEER, &made, now).is_ok());
        assert_eq!(sessions.login(PEER, &made, now), Err(Refused::Wrong));
        let old = ticket("token", SystemTime::now() - Duration::from_secs(121)).unwrap();
        assert_eq!(sessions.login(PEER, &old, now), Err(Refused::Wrong));
        let other = ticket("another", SystemTime::now()).unwrap();
        assert_eq!(sessions.login(PEER, &other, now), Err(Refused::Wrong));
        // A later expiry written into a genuine ticket breaks its seal.
        let stretched = old.replacen("t1.", "t1.9", 1);
        assert_eq!(sessions.login(PEER, &stretched, now), Err(Refused::Wrong));
    }

    #[test]
    fn a_ticket_also_works_through_a_proxy_on_this_computer() {
        const RELAYED: IpAddr = IpAddr::V4(std::net::Ipv4Addr::UNSPECIFIED);
        let sessions = Sessions::default();
        let now = Instant::now();
        let (token, password) = (random_secret().unwrap(), random_secret().unwrap());
        sessions.set_access(access(&token, &password));
        assert_eq!(sessions.login(RELAYED, &token, now), Err(Refused::Wrong));
        let made = ticket(&token, SystemTime::now()).unwrap();
        let session = sessions.login(RELAYED, &made, now).unwrap();
        assert_eq!(sessions.opened_here(&session), Some(true));
        assert_eq!(sessions.login(RELAYED, &made, now), Err(Refused::Wrong));
        // The password says nothing about where the browser is.
        let session = sessions.login(RELAYED, &password, now).unwrap();
        assert_eq!(sessions.opened_here(&session), Some(false));
    }

    #[test]
    fn the_seal_is_hmac_sha_256() {
        // RFC 4231, test case 2.
        assert_eq!(
            hex(&hmac(b"Jefe", b"what do ya want for nothing?")),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
    }

    #[test]
    fn repeated_wrong_tries_have_to_wait_but_not_the_token() {
        let sessions = Sessions::default();
        let (token, password, wrong) = (made_up(), made_up(), made_up());
        sessions.set_access(access(&token, &password));
        let start = Instant::now();
        for _ in 0..FAILURES_BEFORE_WAIT {
            assert_eq!(sessions.login(PEER, &wrong, start), Err(Refused::Wrong));
        }
        assert!(matches!(
            sessions.login(PEER, &password, start),
            Err(Refused::Wait(_))
        ));
        assert!(sessions.login(PEER, &token, start).is_ok());
        assert!(sessions.login(AWAY, &password, start).is_ok());
        assert!(sessions.login(PEER, &password, start + WAIT).is_ok());
    }

    #[test]
    fn guessing_from_many_addresses_is_stopped_too() {
        let sessions = Sessions::default();
        let (password, wrong) = (made_up(), made_up());
        sessions.set_access(access("token", &password));
        let start = Instant::now();
        for host in 0..ALL_FAILURES_BEFORE_WAIT {
            let peer = IpAddr::from([192, 0, 2, host as u8 + 10]);
            assert_eq!(sessions.login(peer, &wrong, start), Err(Refused::Wrong));
        }
        assert!(matches!(
            sessions.login(AWAY, &password, start),
            Err(Refused::Wait(_))
        ));
        assert!(sessions.login(AWAY, &password, start + ALL_WINDOW).is_ok());
    }

    #[test]
    fn one_ipv6_network_counts_as_one_source() {
        let a: IpAddr = "2001:db8::1".parse().unwrap();
        let b: IpAddr = "2001:db8::ffff:2".parse().unwrap();
        assert_eq!(source(a), source(b));
        assert_ne!(source(a), source("2001:db8:0:1::1".parse().unwrap()));
    }

    #[test]
    fn a_session_can_be_ended() {
        let sessions = Sessions::default();
        let (token, none) = (made_up(), String::new());
        sessions.set_access(access(&token, &none));
        let session = sessions.login(PEER, &token, Instant::now()).unwrap();
        sessions.logout(&session);
        assert!(!signed_in(&sessions, &session));
        assert!(!signed_in(&sessions, ""));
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
