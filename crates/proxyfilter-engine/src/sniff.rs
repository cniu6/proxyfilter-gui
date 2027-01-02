//! Host names from the first bytes an app sends.
//!
//! Capturing engines see addresses, not names, so a rule such as
//! `*.example.org` had nothing to match unless FakeIP was on. Most traffic
//! names its host up front: TLS in the ClientHello, plain HTTP in the `Host`
//! header, QUIC in its (publicly decryptable) Initial packet. The bytes are
//! only read, never changed, and a flow only waits for them when a domain rule
//! could still win ([`wants_host`]); every other flow is decided at once.
//! Those still get their name in the connection list, read from the bytes as
//! they are relayed ([`NameProbe`]).

mod quic;

use crate::process::RunningProcessInfo;
use crate::tun::stack::{evaluate_flow_target, preview_flow_target};
use crate::{EngineContext, LoopGuard};
use proxyfilter_core::telemetry::FlowGuard;
use proxyfilter_core::{
    CompiledRuleSnapshot, DnsAndLeakConfig, FlowQuery, MatchOutcome, RuleAction, TransportProtocol,
};
use std::net::{IpAddr, SocketAddr};
use std::time::Duration;
use tokio::net::TcpStream;
use tokio::sync::mpsc;
use tokio::time::Instant;

pub(crate) use quic::initial_host as quic_host;

/// Bytes looked at before giving up; a ClientHello with post-quantum keys is
/// about 2 KiB, request headers with large cookies rarely pass 16 KiB.
const MAX_BYTES: usize = 16 * 1024;
/// How long a protocol that may be waiting for the server gets to speak first.
/// The app is on this machine, so its first bytes come within a few
/// milliseconds; server-first protocols on unusual ports pay this once.
const UNSURE_WAIT: Duration = Duration::from_millis(100);
/// Web clients always speak first; an idle preconnected socket is decided
/// when it is finally used.
const WEB_WAIT: Duration = Duration::from_secs(30);
/// Time for the rest of a first message once its beginning has arrived.
const REST_WAIT: Duration = Duration::from_secs(2);
/// Time for the second half of a ClientHello split over two QUIC datagrams.
pub(crate) const QUIC_WAIT: Duration = Duration::from_millis(150);

/// What the bytes so far say about the host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Found {
    Host(String),
    /// The message is cut short; more bytes may name the host.
    More,
    /// No host name will come.
    Nothing,
}

impl Found {
    pub(crate) fn host(self) -> Option<String> {
        match self {
            Self::Host(host) => Some(host),
            Self::More | Self::Nothing => None,
        }
    }
}

/// Datagrams looked at for a QUIC ClientHello.
const MAX_DATAGRAMS: usize = 4;
/// The outer name of Encrypted Client Hello, shared by every site behind it, so
/// listing it would hide which connection is which.
const ECH_OUTER: &str = "cloudflare-ech.com";

/// Names a listed flow after the host its app asked for, from what is relayed
/// anyway: nothing waits for it and the route is already decided. Feed it what
/// the app sends, from the first byte on.
#[derive(Default)]
pub(crate) struct NameProbe {
    stream: Vec<u8>,
    datagrams: Vec<Vec<u8>>,
    done: bool,
}

impl NameProbe {
    pub(crate) fn new(flow: &FlowGuard) -> Self {
        Self {
            done: !flow.unnamed(),
            ..Self::default()
        }
    }

    /// For a direction that carries no name.
    pub(crate) fn off() -> Self {
        Self {
            done: true,
            ..Self::default()
        }
    }

    pub(crate) fn stream(&mut self, flow: &FlowGuard, data: &[u8]) {
        if self.done || data.is_empty() {
            return;
        }
        let data = &data[..data.len().min(MAX_BYTES - self.stream.len())];
        // The usual case is one whole ClientHello, parsed without a copy.
        let found = if self.stream.is_empty() {
            let found = listed_host(data);
            if found == Found::More {
                self.stream.extend_from_slice(data);
            }
            found
        } else {
            self.stream.extend_from_slice(data);
            listed_host(&self.stream)
        };
        if found != Found::More || self.stream.len() >= MAX_BYTES {
            self.finish(flow, found);
        }
    }

    pub(crate) fn datagram(&mut self, flow: &FlowGuard, data: &[u8]) {
        if self.done {
            return;
        }
        self.datagrams.push(data.to_vec());
        let found = quic_host(&self.datagrams);
        if found != Found::More || self.datagrams.len() >= MAX_DATAGRAMS {
            self.finish(flow, found);
        }
    }

    fn finish(&mut self, flow: &FlowGuard, found: Found) {
        if let Some(host) = found.host().filter(|host| host != ECH_OUTER) {
            flow.name_host(&host);
        }
        *self = Self::off();
    }
}

/// [`tcp_host`], except for a request to an HTTP proxy: the site it names is
/// not what this connection goes to.
fn listed_host(data: &[u8]) -> Found {
    let target = data.split(|b| *b == b' ').nth(1);
    if data.starts_with(b"CONNECT ") || target.is_some_and(|t| t.starts_with(b"http://")) {
        return Found::Nothing;
    }
    tcp_host(data)
}

/// Identity of the app behind a flow, as the rules take it.
pub(crate) type App<'a> = (u32, &'a str, &'a str);

pub(crate) fn app_of(owner: Option<&RunningProcessInfo>) -> App<'_> {
    owner.map_or((0, "", ""), |p| (p.pid, p.name.as_str(), p.path.as_str()))
}

/// Whether a flow known only by address should be asked for its host name.
pub(crate) fn wants_host(
    ctx: &EngineContext,
    snapshot: &CompiledRuleSnapshot,
    app: App<'_>,
    dst: SocketAddr,
    protocol: TransportProtocol,
) -> bool {
    let dns = ctx.dns_cfg.load();
    app.0 != std::process::id()
        && policy_wants_host(&dns, &ctx.loop_guard, snapshot, app, dst, protocol)
}

/// [`wants_host`] for a session that holds on to the policy it started with.
pub(crate) fn policy_wants_host(
    dns: &DnsAndLeakConfig,
    guard: &LoopGuard,
    snapshot: &CompiledRuleSnapshot,
    (pid, name, path): App<'_>,
    dst: SocketAddr,
    protocol: TransportProtocol,
) -> bool {
    // DNS carries no such name, and flows exempt from the rules need none.
    dst.port() != 53
        && snapshot.domain_matters(&FlowQuery {
            process_name: name,
            process_path: path,
            dst_domain: None,
            dst_ip: Some(dst.ip().to_canonical()),
            dst_port: dst.port(),
            protocol,
        })
        && guard
            .auto_bypass_kind(dns, snapshot, pid, name, path, dst.port())
            .is_none_or(|kind| {
                kind == crate::loop_guard::AutoBypassKind::StaticNameList
                    && snapshot.has_process_rule_for(name, path)
            })
}

/// Evaluate a flow with the host name it announced, counting one hit. The
/// flag tells whether the name decided: only then is a proxy asked to connect
/// to the name, otherwise it gets the address the app chose. A name can point
/// elsewhere than the address (fake SNI, custom hosts entries), while a rule
/// for that name says the user wants the site itself, even when local DNS
/// returned a wrong address.
pub(crate) fn evaluate_named(
    ctx: &EngineContext,
    snapshot: &CompiledRuleSnapshot,
    app: App<'_>,
    host: Option<&str>,
    dst: SocketAddr,
    protocol: TransportProtocol,
) -> (MatchOutcome, bool) {
    let dns = ctx.dns_cfg.load();
    let mut outcome =
        evaluate_flow_target(&dns, snapshot, &ctx.loop_guard, app, host, dst, protocol);
    // The rules refuse UDP to a proxy that carries none, but a DNS question can
    // still go through that proxy over TCP.
    if outcome.action == RuleAction::Block {
        let (_, process_name, process_path) = app;
        let query = FlowQuery {
            process_name,
            process_path,
            dst_domain: host,
            dst_ip: (!dst.ip().is_unspecified()).then(|| dst.ip().to_canonical()),
            dst_port: dst.port(),
            protocol,
        };
        outcome = snapshot.dns_over_tcp(&query).unwrap_or(outcome);
    }
    let by_name = host.is_some()
        && preview_flow_target(&dns, snapshot, &ctx.loop_guard, app, None, dst, protocol).rule_id
            != outcome.rule_id;
    (outcome, by_name)
}

fn first_byte_wait(port: u16) -> Duration {
    match port {
        // FTP, SSH, Telnet, SMTP, POP3, IMAP, submission, MySQL, VNC: the server greets.
        21 | 22 | 23 | 25 | 110 | 143 | 587 | 3306 | 5900 => Duration::ZERO,
        80 | 443 | 8080 | 8443 => WEB_WAIT,
        _ => UNSURE_WAIT,
    }
}

/// Look at the first bytes of an accepted connection without consuming them.
pub(crate) async fn peek_host(client: &TcpStream, port: u16) -> Option<String> {
    let wait = first_byte_wait(port);
    if wait.is_zero() {
        return None;
    }
    let mut buf = vec![0u8; MAX_BYTES];
    let first = tokio::time::timeout(wait, client.peek(&mut buf)).await;
    let mut seen = first.ok()?.ok()?;
    let deadline = Instant::now() + REST_WAIT;
    let mut delay_ms = 0u64;
    loop {
        match tcp_host(&buf[..seen]) {
            Found::More if seen > 0 && seen < buf.len() && Instant::now() < deadline => {}
            done => return done.host(),
        }
        // `peek` returns at once while unread bytes are queued; yield once before
        // stepping up (1 -> 2 -> 5 ms) to avoid an unnecessary 15.6 ms timer stall.
        if delay_ms == 0 {
            tokio::task::yield_now().await;
            delay_ms = 1;
        } else {
            tokio::time::sleep(Duration::from_millis(delay_ms)).await;
            delay_ms = (delay_ms * 2).min(5);
        }
        let now = client.peek(&mut buf).await.ok()?;
        if now == 0 {
            return None;
        }
        seen = now;
    }
}

/// Collect the first bytes of a TUN connection until they name a host or
/// never will. The bytes are returned and must be forwarded.
pub(crate) async fn read_host(
    from_app: &mut mpsc::Receiver<Vec<u8>>,
    port: u16,
) -> (Option<String>, Vec<u8>) {
    let mut seen = Vec::new();
    let wait = first_byte_wait(port);
    if wait.is_zero() {
        return (None, seen);
    }
    let mut deadline = Instant::now() + wait;
    loop {
        let Ok(Some(chunk)) = tokio::time::timeout_at(deadline, from_app.recv()).await else {
            return (None, seen);
        };
        if seen.is_empty() {
            deadline = Instant::now() + REST_WAIT;
        }
        seen.extend_from_slice(&chunk);
        match tcp_host(&seen) {
            Found::More if seen.len() < MAX_BYTES => {}
            done => return (done.host(), seen),
        }
    }
}

/// Host named by the start of a TCP stream.
pub(crate) fn tcp_host(data: &[u8]) -> Found {
    match data.first() {
        None => Found::More,
        Some(0x16) => tls_host(data),
        Some(b) if b.is_ascii_uppercase() => http_host(data),
        Some(_) => Found::Nothing,
    }
}

/// A usable domain name out of announced text: no address, no port, lower case.
fn clean_host(raw: &[u8]) -> Found {
    let host = std::str::from_utf8(raw)
        .ok()
        .map(|h| h.trim().trim_end_matches('.').to_ascii_lowercase())
        .filter(|h| {
            !h.is_empty()
                && h.len() <= 253
                && h.parse::<IpAddr>().is_err()
                && h.split('.').all(|label| {
                    (1..=63).contains(&label.len())
                        && label
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
                })
        });
    host.map_or(Found::Nothing, Found::Host)
}

fn tls_host(mut data: &[u8]) -> Found {
    // A ClientHello may be spread over several handshake records, and TLS 1.3
    // 0-RTT flights coalesce ChangeCipherSpec / ApplicationData right after it.
    let mut hello = Vec::new();
    while !data.is_empty() {
        let [kind, major, _, hi, lo, rest @ ..] = data else {
            break;
        };
        let len = usize::from(u16::from_be_bytes([*hi, *lo]));
        if *kind != 0x16 {
            return if hello_complete(&hello) {
                client_hello_host(&hello)
            } else {
                Found::Nothing
            };
        }
        if *major != 3 || len == 0 || len > 16_640 {
            return Found::Nothing;
        }
        let take = len.min(rest.len());
        hello.extend_from_slice(&rest[..take]);
        data = &rest[take..];
        if hello_complete(&hello) || take < len {
            break;
        }
    }
    client_hello_host(&hello)
}

fn hello_msg_len(hello: &[u8]) -> Option<usize> {
    let [_, a, b, c, ..] = hello else {
        return None;
    };
    Some((usize::from(*a) << 16) | (usize::from(*b) << 8) | usize::from(*c))
}

fn hello_complete(hello: &[u8]) -> bool {
    hello_msg_len(hello).is_some_and(|len| hello.len() >= 4 + len)
}

/// Cursor that tells "cut short" from "malformed".
struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (head, tail) = self.0.split_at_checked(n)?;
        self.0 = tail;
        Some(head)
    }

    fn uint(&mut self, bytes: usize) -> Option<usize> {
        Some(
            self.take(bytes)?
                .iter()
                .fold(0, |n, b| n << 8 | usize::from(*b)),
        )
    }

    /// A vector prefixed with its length in `bytes` bytes.
    fn vector(&mut self, bytes: usize) -> Option<&'a [u8]> {
        let len = self.uint(bytes)?;
        self.take(len)
    }
}

/// `server_name` of a TLS ClientHello handshake message.
pub(super) fn client_hello_host(hello: &[u8]) -> Found {
    if hello.first().is_some_and(|kind| *kind != 1) {
        return Found::Nothing;
    }
    let Some(msg_len) = hello_msg_len(hello) else {
        return Found::More;
    };
    if msg_len < 2 + 32 + 1 + 2 + 1 {
        return Found::Nothing;
    }
    let complete = hello.len() >= 4 + msg_len;
    let window = if complete {
        &hello[..4 + msg_len]
    } else {
        hello
    };
    let fallback = if complete {
        Found::Nothing
    } else {
        Found::More
    };
    let scan = || -> Option<Found> {
        let mut r = Reader(window);
        r.take(4 + 2 + 32)?; // header, version, random
        r.vector(1)?; // session id
        r.vector(2)?; // cipher suites
        r.vector(1)?; // compression methods
        if r.0.is_empty() {
            return Some(if complete {
                Found::Nothing
            } else {
                Found::More
            });
        }
        let total = r.uint(2)?;
        if complete && total > r.0.len() {
            return Some(Found::Nothing);
        }
        let mut left = total;
        while left > 0 {
            if left < 4 {
                return Some(Found::Nothing);
            }
            let kind = r.uint(2)?;
            let ext_len = r.uint(2)?;
            if 4 + ext_len > left {
                return Some(Found::Nothing);
            }
            let body = r.take(ext_len)?;
            left -= 4 + ext_len;
            if kind == 0 {
                let mut names = Reader(body);
                let Some(list) = names.vector(2) else {
                    return Some(Found::Nothing);
                };
                if !names.0.is_empty() {
                    return Some(Found::Nothing);
                }
                let mut list = Reader(list);
                while !list.0.is_empty() {
                    let (Some(ty), Some(name)) = (list.uint(1), list.vector(2)) else {
                        return Some(Found::Nothing);
                    };
                    if ty == 0 {
                        return Some(clean_host(name));
                    }
                }
                return Some(Found::Nothing);
            }
        }
        Some(Found::Nothing)
    };
    scan().unwrap_or(fallback)
}

fn http_host(data: &[u8]) -> Found {
    const METHODS: [&[u8]; 9] = [
        b"GET ",
        b"POST ",
        b"HEAD ",
        b"PUT ",
        b"DELETE ",
        b"OPTIONS ",
        b"PATCH ",
        b"CONNECT ",
        b"TRACE ",
    ];
    if !METHODS.iter().any(|m| {
        let n = m.len().min(data.len());
        data[..n] == m[..n]
    }) {
        return Found::Nothing;
    }
    // The last piece has no line end yet, so it is not read.
    let mut lines = data.split_inclusive(|b| *b == b'\n').skip(1);
    lines
        .find_map(|line| {
            let line = line.strip_suffix(b"\n")?;
            let line = line.strip_suffix(b"\r").unwrap_or(line);
            if line.is_empty() {
                return Some(Found::Nothing);
            }
            let colon = line.iter().position(|b| *b == b':')?;
            if !line[..colon].eq_ignore_ascii_case(b"host") {
                return None;
            }
            let value = &line[colon + 1..];
            // `host:port`; an IPv6 literal in brackets fails the name check.
            let end = value.iter().position(|b| *b == b':');
            Some(clean_host(&value[..end.unwrap_or(value.len())]))
        })
        .unwrap_or(Found::More)
}

#[cfg(test)]
pub(crate) mod tests;
