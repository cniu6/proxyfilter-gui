//! The HTTP side of the web console: its sockets, its files and sign-in.
//!
//! Everything lives under the secret entry path. A request that does not start
//! with it has its connection closed with no answer, so that a scan learns
//! nothing about what is listening.
//!
//! It runs on a thread and runtime of its own, so a call into the core can
//! block without stalling the proxy. Calls run on the blocking pool.

use super::auth::{host_allowed, same, Refused, Sessions};
use super::origin::{self, Slots};
use super::{assets, Api};
use flate2::{write::GzEncoder, Compression};
use http_body_util::{BodyExt, Full, Limited};
use hyper::body::{Bytes, Incoming};
use hyper::header::{self, HeaderMap, HeaderValue};
use hyper::service::service_fn;
use hyper::{Method, Request, Response, StatusCode};
use hyper_util::rt::{TokioIo, TokioTimer};
use serde_json::{json, Value};
use std::io::Write;
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::{watch, Semaphore};

/// Only gzip API JSON replies large enough to offset header/compression work.
const GZIP_API_MIN_BYTES: usize = 1024;

const MAX_BODY: usize = 4 * 1024 * 1024;
/// Before signing in, a request holds a password and nothing else.
const MAX_LOGIN_BODY: usize = 16 * 1024;
const HEADER_TIMEOUT: Duration = Duration::from_secs(15);
/// For all of a request's body, however slowly it comes.
const BODY_TIMEOUT: Duration = Duration::from_secs(60);
/// Only a page of this server can set it without a preflight, which is refused.
const CSRF_HEADER: &str = "x-proxyfilter";

/// Open sockets. Dropping this closes them and every connection.
pub(crate) struct Server {
    stop: watch::Sender<bool>,
    thread: Option<std::thread::JoinHandle<()>>,
    pub(crate) listening: Vec<SocketAddr>,
    /// Sockets that could not be opened, with the system's reason.
    pub(crate) failed: Vec<(SocketAddr, String)>,
}

struct Shared {
    sessions: Arc<Sessions>,
    api: Arc<dyn Api>,
    relayed: origin::Relayed,
}

/// Bound concurrent socket-table probes for freshly accepted loopback peers.
const MAX_LOOPBACK_PROBES: usize = 64;

/// One accepted connection.
struct Caller {
    /// Resolved connection origin (`0.0.0.0` for loopback peers relayed by a local proxy).
    origin: IpAddr,
}

impl Caller {
    /// Who is asking, as `Sessions` counts and trusts them: a loopback address
    /// only for a program on this computer that asks for itself.
    fn origin(&self, request_relayed: bool) -> IpAddr {
        if request_relayed {
            return origin::of(self.origin, || true);
        }
        self.origin
    }
}

impl Server {
    pub(crate) fn start(
        wanted: &[SocketAddr],
        sessions: Arc<Sessions>,
        api: Arc<dyn Api>,
    ) -> std::io::Result<Self> {
        Self::start_with(wanted, sessions, api, origin::relayed_by_proxy)
    }

    fn start_with(
        wanted: &[SocketAddr],
        sessions: Arc<Sessions>,
        api: Arc<dyn Api>,
        relayed: origin::Relayed,
    ) -> std::io::Result<Self> {
        let mut sockets = Vec::new();
        let mut listening = Vec::new();
        let mut failed = Vec::new();
        for addr in wanted {
            let bound = std::net::TcpListener::bind(addr).and_then(|socket| {
                socket.set_nonblocking(true)?;
                Ok((socket.local_addr()?, socket))
            });
            match bound {
                Ok((local, socket)) => {
                    listening.push(local);
                    sockets.push(socket);
                }
                // `[::]` already answers IPv4 on this port.
                Err(error)
                    if error.kind() == std::io::ErrorKind::AddrInUse
                        && addr.is_ipv4()
                        && listening.iter().any(|open: &SocketAddr| {
                            open.is_ipv6()
                                && open.ip().is_unspecified()
                                && open.port() == addr.port()
                        }) => {}
                Err(error) => failed.push((*addr, error.to_string())),
            }
        }
        let (stop, stopped) = watch::channel(false);
        let thread = if sockets.is_empty() {
            None
        } else {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .max_blocking_threads(8)
                .thread_name("proxyfilter-web-call")
                .build()?;
            let shared = Arc::new(Shared {
                sessions,
                api,
                relayed,
            });
            Some(
                std::thread::Builder::new()
                    .name("proxyfilter-web".into())
                    .spawn(move || {
                        runtime.block_on(serve(sockets, shared, stopped));
                        // A call still running must not hold up a settings change.
                        runtime.shutdown_background();
                    })?,
            )
        };
        Ok(Self {
            stop,
            thread,
            listening,
            failed,
        })
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.stop.send(true);
        if let Some(thread) = self.thread.take() {
            // The server is never dropped from its own thread, but a panic
            // there would otherwise join itself.
            if thread.thread().id() != std::thread::current().id() {
                let _ = thread.join();
            }
        }
    }
}

async fn serve(
    sockets: Vec<std::net::TcpListener>,
    shared: Arc<Shared>,
    mut stopped: watch::Receiver<bool>,
) {
    let slots = Arc::new(Slots::default());
    let probes = Arc::new(Semaphore::new(MAX_LOOPBACK_PROBES));
    for socket in sockets {
        let Ok(socket) = tokio::net::TcpListener::from_std(socket) else {
            continue;
        };
        let shared = shared.clone();
        let slots = slots.clone();
        let probes = probes.clone();
        tokio::spawn(async move {
            loop {
                let Ok((stream, peer)) = socket.accept().await else {
                    // Out of file handles, or the adapter went away.
                    tokio::time::sleep(Duration::from_millis(200)).await;
                    continue;
                };
                let Ok(here) = stream.local_addr() else {
                    continue;
                };
                // Avoid 40ms Nagle + delayed-ACK stalls on small keep-alive RPCs.
                let _ = stream.set_nodelay(true);
                let peer_ip = peer.ip().to_canonical();
                if !peer_ip.is_loopback() {
                    let Some(slot) = slots.take(peer_ip, false) else {
                        continue;
                    };
                    let shared = shared.clone();
                    let caller = Arc::new(Caller { origin: peer_ip });
                    tokio::spawn(async move {
                        serve_connection(stream, shared, caller).await;
                        drop(slot);
                    });
                    continue;
                }
                let Ok(permit) = probes.clone().try_acquire_owned() else {
                    continue;
                };
                let shared = shared.clone();
                let slots = slots.clone();
                tokio::spawn(async move {
                    let relayed = shared.relayed;
                    // The socket table is read from the system, which may block.
                    let is_relayed = tokio::task::spawn_blocking(move || relayed(peer, here))
                        .await
                        .unwrap_or(true);
                    drop(permit);
                    let Some(slot) = slots.take(peer_ip, is_relayed) else {
                        return;
                    };
                    let caller = Arc::new(Caller {
                        origin: origin::of(peer_ip, || is_relayed),
                    });
                    serve_connection(stream, shared, caller).await;
                    drop(slot);
                });
            }
        });
    }
    let _ = stopped.wait_for(|stop| *stop).await;
}

async fn serve_connection(stream: tokio::net::TcpStream, shared: Arc<Shared>, caller: Arc<Caller>) {
    let service = service_fn(move |request| {
        let (shared, caller) = (shared.clone(), caller.clone());
        async move { respond(&shared, &caller, request).await.ok_or(Unanswered) }
    });
    let _ = hyper::server::conn::http1::Builder::new()
        .timer(TokioTimer::new())
        .header_read_timeout(HEADER_TIMEOUT)
        .serve_connection(TokioIo::new(stream), service)
        .await;
}

/// Makes the connection close without a byte sent back.
#[derive(Debug)]
struct Unanswered;

impl std::fmt::Display for Unanswered {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("unanswered")
    }
}

impl std::error::Error for Unanswered {}

type Answer = Response<Full<Bytes>>;

/// The part of `path` after the entry, without its leading slash; `None` when
/// the path is not under the entry. The inner `None` is the entry itself,
/// without a slash after it.
fn under_entry<'a>(path: &'a str, entry: &str) -> Option<Option<&'a str>> {
    let path = path.strip_prefix('/')?;
    let (first, rest) = match path.split_once('/') {
        Some((first, rest)) => (first, Some(rest)),
        None => (path, None),
    };
    (!entry.is_empty() && same(first, entry)).then_some(rest)
}

fn insert_security_headers(headers: &mut HeaderMap, cache_control: &'static str) {
    for (name, value) in [
        (header::CACHE_CONTROL, cache_control),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        (header::X_FRAME_OPTIONS, "DENY"),
        (header::REFERRER_POLICY, "no-referrer"),
        (
            header::CONTENT_SECURITY_POLICY,
            "default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; \
             style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; \
             frame-ancestors 'none'; base-uri 'none'; form-action 'self'",
        ),
    ] {
        headers.insert(name, HeaderValue::from_static(value));
    }
}

fn answer(status: StatusCode, content_type: &'static str, body: impl Into<Bytes>) -> Answer {
    let mut response = Response::new(Full::new(body.into()));
    *response.status_mut() = status;
    let headers = response.headers_mut();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    insert_security_headers(headers, "no-store");
    response
}

fn accepts_gzip(headers: &HeaderMap) -> bool {
    let Some(raw) = headers
        .get(header::ACCEPT_ENCODING)
        .and_then(|v| v.to_str().ok())
    else {
        return false;
    };
    raw.split(',').any(|part| {
        let mut pieces = part.split(';');
        let Some(name) = pieces.next().map(str::trim) else {
            return false;
        };
        if !name.eq_ignore_ascii_case("gzip") {
            return false;
        }
        !pieces.any(|param| {
            let p = param.trim();
            p.strip_prefix("q=")
                .or_else(|| p.strip_prefix("Q="))
                .is_some_and(|q| q.trim().parse::<f32>().ok() == Some(0.0))
        })
    })
}

fn matches_etag(headers: &HeaderMap, etag: &str) -> bool {
    let Some(raw) = headers
        .get(header::IF_NONE_MATCH)
        .and_then(|v| v.to_str().ok())
    else {
        return false;
    };
    raw.split(',').any(|candidate| {
        let tag = candidate.trim();
        let normalized = tag.strip_prefix("W/").unwrap_or(tag);
        normalized == "*" || normalized == etag
    })
}

fn static_answer(
    request_headers: &HeaderMap,
    content_type: &'static str,
    body: impl Into<Bytes>,
    etag: &str,
    gzipped: bool,
    vary_encoding: bool,
) -> Answer {
    let mut response = if matches_etag(request_headers, etag) {
        let mut resp = Response::new(Full::new(Bytes::new()));
        *resp.status_mut() = StatusCode::NOT_MODIFIED;
        resp
    } else {
        let mut resp = Response::new(Full::new(body.into()));
        *resp.status_mut() = StatusCode::OK;
        resp.headers_mut()
            .insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
        if gzipped {
            resp.headers_mut()
                .insert(header::CONTENT_ENCODING, HeaderValue::from_static("gzip"));
        }
        resp
    };
    let headers = response.headers_mut();
    insert_security_headers(headers, "private, no-cache");
    if let Ok(value) = HeaderValue::from_str(etag) {
        headers.insert(header::ETAG, value);
    }
    if vary_encoding {
        headers.insert(header::VARY, HeaderValue::from_static("Accept-Encoding"));
    }
    response
}

fn gzip_bytes(raw: &[u8]) -> Option<Vec<u8>> {
    let mut encoder = GzEncoder::new(Vec::new(), Compression::fast());
    encoder.write_all(raw).ok()?;
    encoder.finish().ok()
}

fn reply(status: StatusCode, body: &Value) -> Answer {
    answer(status, "application/json", body.to_string())
}

fn refuse(status: StatusCode, error: &str) -> Answer {
    reply(status, &json!({ "error": error }))
}

async fn font_answer(path: &str, request_headers: &HeaderMap) -> Answer {
    let found = super::fonts::installed();
    if path == "/api/fonts" {
        return reply(StatusCode::OK, &json!(found.len()));
    }
    let Some(index) = path
        .strip_prefix("/api/font/")
        .and_then(|s| s.parse::<usize>().ok())
        .filter(|&i| i < found.len())
    else {
        return refuse(StatusCode::NOT_FOUND, "not_found");
    };
    // Read, hash, and gzip the font off the single-threaded HTTP reactor.
    let cached = tokio::task::spawn_blocking(move || super::fonts::load_cached(index))
        .await
        .ok()
        .flatten();
    let Some(font) = cached else {
        return refuse(StatusCode::NOT_FOUND, "not_found");
    };
    let send_gz = accepts_gzip(request_headers) && font.gz.len() < font.raw.len();
    let body = if send_gz {
        font.gz.clone()
    } else {
        font.raw.clone()
    };
    static_answer(request_headers, "font/ttf", body, &font.etag, send_gz, true)
}

fn header_text<'a>(request: &'a Request<Incoming>, name: &str) -> Option<&'a str> {
    request.headers().get(name)?.to_str().ok()
}

/// The cookie is per port: two consoles on one host must not share it.
fn cookie_name(host: &str) -> String {
    let port = host
        .rsplit_once(':')
        .and_then(|(_, port)| port.parse::<u16>().ok())
        .unwrap_or(80);
    format!("pf_session_{port}")
}

fn session_cookie(cookie: &str, id: &str, entry: &str, max_age: u32) -> Option<HeaderValue> {
    HeaderValue::from_str(&format!(
        "{cookie}={id}; HttpOnly; SameSite=Strict; Path=/{entry}/; Max-Age={max_age}"
    ))
    .ok()
}

fn session<'a>(request: &'a Request<Incoming>, name: &str) -> Option<&'a str> {
    header_text(request, "cookie")?
        .split(';')
        .filter_map(|pair| pair.trim().split_once('='))
        .find(|(key, _)| *key == name)
        .map(|(_, value)| value)
}

/// `None` closes the connection without an answer.
async fn respond(
    shared: &Arc<Shared>,
    caller: &Caller,
    request: Request<Incoming>,
) -> Option<Answer> {
    let host = header_text(&request, "host").map(str::to_owned)?;
    if !host_allowed(&host) {
        return None;
    }
    let entry = shared.sessions.entry();
    let Some(rest) = under_entry(request.uri().path(), &entry)? else {
        // Relative addresses in the page need the slash.
        let mut response = answer(StatusCode::PERMANENT_REDIRECT, "text/plain", "");
        let target = HeaderValue::from_str(&format!("/{entry}/")).ok()?;
        response.headers_mut().insert(header::LOCATION, target);
        return Some(response);
    };
    let path = format!("/{rest}");
    Some(serve_path(shared, caller, request, &host, &entry, path).await)
}

async fn serve_path(
    shared: &Arc<Shared>,
    caller: &Caller,
    request: Request<Incoming>,
    host: &str,
    entry: &str,
    path: String,
) -> Answer {
    let cookie = cookie_name(host);
    let opened_here = session(&request, &cookie).and_then(|id| shared.sessions.opened_here(id));
    let signed_in = opened_here.is_some();
    // Through a proxy on this computer, a browser that the program opened is
    // still this computer's.
    let ours = |origin: IpAddr| {
        origin.is_loopback() || (origin.is_unspecified() && opened_here == Some(true))
    };
    let relayed = origin::names_a_relay(request.headers());
    if request.method() == Method::GET {
        if path == "/api/session" {
            let local = ours(caller.origin(relayed));
            return reply(
                StatusCode::OK,
                &json!({
                    "signedIn": signed_in,
                    "app": assets::has_app(),
                    "passwordSet": shared.sessions.password_set(),
                    "local": local,
                    "text": assets::sign_in_text(),
                }),
            );
        }
        // The interface's own fonts, so the page is set in the same type as
        // the window. Only for this user: they are the computer's files.
        if path == "/api/fonts" || path.starts_with("/api/font/") {
            if !signed_in {
                return refuse(StatusCode::UNAUTHORIZED, "signed_out");
            }
            return font_answer(&path, request.headers()).await;
        }
        if let Some((content_type, body, etag)) = assets::packed(&path) {
            return static_answer(request.headers(), content_type, body, etag, true, false);
        }
        return match assets::asset(&path) {
            Some((content_type, body, Some(etag))) => {
                static_answer(request.headers(), content_type, body, etag, false, false)
            }
            Some((content_type, body, None)) => answer(StatusCode::OK, content_type, body),
            None => refuse(StatusCode::NOT_FOUND, "not_found"),
        };
    }
    if request.method() != Method::POST {
        return refuse(StatusCode::METHOD_NOT_ALLOWED, "method");
    }
    // Another site can neither add this header nor name itself as our origin.
    if header_text(&request, CSRF_HEADER).is_none()
        || header_text(&request, "origin").is_some_and(|origin| origin != format!("http://{host}"))
    {
        return refuse(StatusCode::FORBIDDEN, "origin");
    }
    let want_gzip = accepts_gzip(request.headers());
    let largest = match (signed_in, path.as_str()) {
        (true, _) => MAX_BODY,
        (false, "/api/login") => MAX_LOGIN_BODY,
        (false, _) => return refuse(StatusCode::UNAUTHORIZED, "signed_out"),
    };
    let current = session(&request, &cookie).map(str::to_owned);
    let body = Limited::new(request.into_body(), largest).collect();
    let body = match tokio::time::timeout(BODY_TIMEOUT, body).await {
        Ok(Ok(body)) => body,
        Ok(Err(_)) => return refuse(StatusCode::PAYLOAD_TOO_LARGE, "body"),
        Err(_) => return refuse(StatusCode::REQUEST_TIMEOUT, "body"),
    };
    let Ok(body) = serde_json::from_slice::<Value>(&body.to_bytes()) else {
        return refuse(StatusCode::BAD_REQUEST, "json");
    };
    let peer = caller.origin(relayed);
    match path.as_str() {
        "/api/login" => {
            let secret = body["secret"].as_str().unwrap_or_default().to_owned();
            let sessions = shared.sessions.clone();
            // Checking a password is slow on purpose.
            let outcome =
                tokio::task::spawn_blocking(move || sessions.login(peer, &secret, Instant::now()))
                    .await;
            match outcome {
                Ok(Ok(id)) => {
                    let mut response = reply(StatusCode::OK, &json!({ "signedIn": true }));
                    if let Some(value) = session_cookie(&cookie, &id, entry, 2_592_000) {
                        response.headers_mut().insert(header::SET_COOKIE, value);
                    }
                    response
                }
                Ok(Err(Refused::Wrong)) => refuse(StatusCode::UNAUTHORIZED, "secret"),
                Ok(Err(Refused::Wait(seconds))) => reply(
                    StatusCode::TOO_MANY_REQUESTS,
                    &json!({ "error": "wait", "seconds": seconds }),
                ),
                Err(_) => refuse(StatusCode::INTERNAL_SERVER_ERROR, "call"),
            }
        }
        "/api/logout" => {
            if let Some(id) = current {
                shared.sessions.logout(&id);
            }
            let mut response = reply(StatusCode::OK, &json!({ "signedIn": false }));
            if let Some(value) = session_cookie(&cookie, "", entry, 0) {
                response.headers_mut().insert(header::SET_COOKIE, value);
            }
            response
        }
        "/api/call" => {
            let Some(method) = body["method"].as_str().map(str::to_owned) else {
                return refuse(StatusCode::BAD_REQUEST, "method");
            };
            let params = body.get("params").cloned().unwrap_or(Value::Null);
            let api = shared.api.clone();
            let local = ours(peer);
            let outcome = tokio::task::spawn_blocking(move || {
                let text = api.call_json(&method, params, local)?;
                if want_gzip && text.len() >= GZIP_API_MIN_BYTES {
                    if let Some(gz) = gzip_bytes(text.as_bytes()) {
                        if gz.len() < text.len() {
                            return Some((Bytes::from(gz), true));
                        }
                    }
                }
                Some((Bytes::from(text), false))
            })
            .await;
            match outcome {
                Ok(Some((bytes, compressed))) => {
                    let mut response = answer(StatusCode::OK, "application/json", bytes);
                    if compressed {
                        response
                            .headers_mut()
                            .insert(header::CONTENT_ENCODING, HeaderValue::from_static("gzip"));
                        response
                            .headers_mut()
                            .insert(header::VARY, HeaderValue::from_static("Accept-Encoding"));
                    }
                    response
                }
                Ok(None) => refuse(StatusCode::NOT_FOUND, "method"),
                Err(_) => refuse(StatusCode::INTERNAL_SERVER_ERROR, "call"),
            }
        }
        _ => refuse(StatusCode::NOT_FOUND, "not_found"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::web::auth::Access;
    use std::io::{Read, Write};

    struct Echo;

    impl Api for Echo {
        fn call(&self, method: &str, params: Value, local: bool) -> Option<Value> {
            match method {
                "echo" => Some(json!({ "result": params })),
                "local" => Some(json!({ "local": local })),
                _ => None,
            }
        }
    }

    const ENTRY: &str = "secret-entry";

    /// The console's password in these tests, the same for the whole run.
    fn chosen() -> &'static str {
        static CHOSEN: std::sync::OnceLock<String> = std::sync::OnceLock::new();
        CHOSEN.get_or_init(crate::web::made_up)
    }

    /// These tests ask from the process the console is in, as this program's
    /// own proxy does, so they say themselves whether that counts as one.
    fn start() -> Server {
        start_seeing(|_, _| false)
    }

    fn start_seeing(relayed: origin::Relayed) -> Server {
        let sessions = Arc::new(Sessions::default());
        sessions.set_access(Access {
            token: "right".into(),
            entry: ENTRY.into(),
            password: proxyfilter_core::password::hash_password(chosen()).unwrap(),
        });
        let any = ["127.0.0.1:0".parse().unwrap()];
        Server::start_with(&any, sessions, Arc::new(Echo), relayed).unwrap()
    }

    /// Everything the server sends before it closes, which may be nothing.
    fn exchange(addr: SocketAddr, head: &str, body: &str) -> String {
        let mut stream = std::net::TcpStream::connect(addr).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(20)))
            .unwrap();
        // In one piece: `write!` on a socket sends the body separately, and a
        // server that answers from the head alone then closes with it unread,
        // which resets the connection on macOS.
        let request = format!(
            "{head}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        stream.write_all(request.as_bytes()).unwrap();
        let mut text = Vec::new();
        // A connection dropped with the request unread may reset instead.
        let _ = stream.read_to_end(&mut text);
        String::from_utf8_lossy(&text).into_owned()
    }

    fn send(addr: SocketAddr, head: &str, body: &str) -> (u16, String) {
        let text = exchange(addr, head, body);
        (text[9..12].parse().unwrap(), text)
    }

    fn post(addr: SocketAddr, path: &str, extra: &str, body: &str) -> (u16, String) {
        send(
            addr,
            &format!("POST /{ENTRY}{path} HTTP/1.1\r\nHost: {addr}\r\nX-ProxyFilter: 1{extra}"),
            body,
        )
    }

    fn get(addr: SocketAddr, path: &str) -> (u16, String) {
        send(addr, &format!("GET {path} HTTP/1.1\r\nHost: {addr}"), "")
    }

    fn signed_in_cookie(addr: SocketAddr, secret: &str) -> String {
        let body = json!({ "secret": secret }).to_string();
        let (status, text) = post(addr, "/api/login", "", &body);
        assert_eq!(status, 200, "{text}");
        let line = text
            .lines()
            .find_map(|line| line.strip_prefix("set-cookie: "))
            .unwrap();
        assert!(line.contains("HttpOnly") && line.contains("SameSite=Strict"));
        assert!(line.contains(&format!("Path=/{ENTRY}/")), "{line}");
        line.split(';').next().unwrap().to_owned()
    }

    const CALL: &str = r#"{"method":"echo","params":7}"#;

    #[test]
    fn calls_need_a_signed_in_browser() {
        let server = start();
        let addr = server.listening[0];
        assert_eq!(post(addr, "/api/call", "", CALL).0, 401);
        assert_eq!(post(addr, "/api/login", "", r#"{"secret":"no"}"#).0, 401);
        for secret in ["right", chosen()] {
            let cookie = format!("\r\nCookie: {}", signed_in_cookie(addr, secret));
            let (status, text) = post(addr, "/api/call", &cookie, CALL);
            assert_eq!(status, 200);
            assert!(text.ends_with(r#"{"result":7}"#), "{text}");
            assert_eq!(post(addr, "/api/logout", &cookie, "{}").0, 200);
            assert_eq!(post(addr, "/api/call", &cookie, CALL).0, 401);
        }
    }

    #[test]
    fn a_browser_behind_a_proxy_is_not_this_computer() {
        let ask = |addr: SocketAddr, extra: &str| {
            let cookie = signed_in_cookie(addr, chosen());
            let extra = format!("\r\nCookie: {cookie}{extra}");
            post(addr, "/api/call", &extra, r#"{"method":"local"}"#).1
        };
        let direct = start();
        let addr = direct.listening[0];
        assert!(ask(addr, "").ends_with(r#"{"local":true}"#));
        // A reverse proxy in front of the console says who it asks for.
        let forwarded = ask(addr, "\r\nX-Forwarded-For: 192.168.1.9");
        assert!(forwarded.ends_with(r#"{"local":false}"#), "{forwarded}");

        // The connection comes from this very process, like the proxy's own.
        let relayed = start_seeing(origin::relayed_by_proxy);
        let addr = relayed.listening[0];
        assert!(ask(addr, "").ends_with(r#"{"local":false}"#));
        let session = get(addr, &format!("/{ENTRY}/api/session")).1;
        assert!(session.contains(r#""local":false"#), "{session}");
        // The token works on this computer only.
        assert_eq!(post(addr, "/api/login", "", r#"{"secret":"right"}"#).0, 401);
    }

    /// The link the program opens signs in without a password and keeps this
    /// computer's rights, whatever proxy the browser goes through.
    #[test]
    fn a_browser_the_program_opened_stays_this_computers_behind_a_proxy() {
        let relayed = start_seeing(origin::relayed_by_proxy);
        let addr = relayed.listening[0];
        let link = crate::web::auth::ticket("right", std::time::SystemTime::now()).unwrap();
        let cookie = format!("\r\nCookie: {}", signed_in_cookie(addr, &link));
        for extra in ["", "\r\nX-Forwarded-For: 127.0.0.1"] {
            let head = format!("{cookie}{extra}");
            let answer = post(addr, "/api/call", &head, r#"{"method":"local"}"#).1;
            assert!(answer.ends_with(r#"{"local":true}"#), "{answer}");
        }
        let secret = json!({ "secret": link }).to_string();
        assert_eq!(post(addr, "/api/login", "", &secret).0, 401, "used up");
    }

    #[test]
    fn a_large_body_is_only_read_from_a_signed_in_browser() {
        let server = start();
        let addr = server.listening[0];
        let large = json!({ "method": "echo", "params": "x".repeat(32 * 1024) }).to_string();
        let head = format!("POST /{ENTRY}/api/login HTTP/1.1\r\nHost: {addr}\r\nX-ProxyFilter: 1");
        // Closing with the rest unread may reset the connection first.
        let text = exchange(addr, &head, &large);
        assert!(text.is_empty() || text.contains(" 413 "), "{text}");
        let cookie = format!("\r\nCookie: {}", signed_in_cookie(addr, "right"));
        assert_eq!(post(addr, "/api/call", &cookie, &large).0, 200);
    }

    #[test]
    fn another_site_cannot_use_the_browser() {
        let server = start();
        let addr = server.listening[0];
        let cookie = signed_in_cookie(addr, "right");
        // A form or a simple request has no custom header.
        let head = format!("POST /{ENTRY}/api/call HTTP/1.1\r\nHost: {addr}\r\nCookie: {cookie}");
        assert_eq!(send(addr, &head, CALL).0, 403);
        let foreign = format!("\r\nCookie: {cookie}\r\nOrigin: http://evil.example");
        assert_eq!(post(addr, "/api/call", &foreign, CALL).0, 403);
        let own = format!("\r\nCookie: {cookie}\r\nOrigin: http://{addr}");
        assert_eq!(post(addr, "/api/call", &own, CALL).0, 200);
        // A rebound domain name reaches the socket with its own Host.
        let head = format!("GET /{ENTRY}/ HTTP/1.1\r\nHost: evil.example");
        assert_eq!(exchange(addr, &head, ""), "");
        let preflight = format!("OPTIONS /{ENTRY}/api/call HTTP/1.1\r\nHost: {addr}");
        assert_eq!(send(addr, &preflight, "").0, 405);
    }

    #[test]
    fn without_the_entry_nothing_at_all_is_answered() {
        let server = start();
        let addr = server.listening[0];
        for path in [
            "/",
            "/index.html",
            "/login.js",
            "/style.css",
            "/favicon.ico",
            "/api/session",
            "/api/fonts",
            "/secret-entr",
            "/secret-entry2/",
            "/SECRET-ENTRY/",
            "//secret-entry/",
            "/x/secret-entry/",
        ] {
            for method in ["GET", "HEAD", "POST", "OPTIONS"] {
                let head = format!("{method} {path} HTTP/1.1\r\nHost: {addr}\r\nX-ProxyFilter: 1");
                assert_eq!(exchange(addr, &head, ""), "", "{method} {path}");
            }
        }
        // Nor is a right password or token worth anything there.
        let head = format!("POST /api/login HTTP/1.1\r\nHost: {addr}\r\nX-ProxyFilter: 1");
        assert_eq!(exchange(addr, &head, r#"{"secret":"right"}"#), "");
    }

    #[test]
    fn the_sign_in_page_is_served_under_the_entry() {
        let server = start();
        let addr = server.listening[0];
        let under = |path: &str| get(addr, &format!("/{ENTRY}{path}"));
        let (status, text) = under("");
        assert_eq!(status, 308);
        assert!(text.contains(&format!("location: /{ENTRY}/")), "{text}");
        let (status, text) = under("/");
        assert_eq!(status, 200);
        assert!(text.contains("content-security-policy"), "{text}");
        assert!(text.contains("<form"));
        assert!(text.contains(r#"src="login.js""#), "relative: {text}");
        assert_eq!(under("/login.js").0, 200);
        let session = under("/api/session").1;
        assert!(session.contains(r#""signedIn":false"#), "{session}");
        assert!(session.contains(r#""passwordSet":true"#), "{session}");
        assert_eq!(under("/../web.json").0, 404);
        assert_eq!(under("/web.json").0, 404);
    }

    #[test]
    fn a_taken_port_is_reported_and_stopping_frees_it() {
        let taken = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = taken.local_addr().unwrap();
        let sessions = Arc::new(Sessions::default());
        let server = Server::start(&[addr], sessions.clone(), Arc::new(Echo)).unwrap();
        assert!(server.listening.is_empty());
        assert_eq!(server.failed[0].0, addr);
        drop((server, taken));
        let server = Server::start(&[addr], sessions.clone(), Arc::new(Echo)).unwrap();
        assert_eq!(server.listening, [addr]);
        drop(server);
        std::net::TcpListener::bind(addr).expect("the port is free again");
    }

    #[test]
    fn static_assets_support_etag_revalidation_and_fonts_stay_authenticated() {
        let server = start();
        let addr = server.listening[0];
        let (status, first) = get(addr, &format!("/{ENTRY}/login.js"));
        assert_eq!(status, 200);
        let etag = first
            .lines()
            .find_map(|line| line.strip_prefix("etag: "))
            .expect("etag header");
        let (status, revalidated) = send(
            addr,
            &format!("GET /{ENTRY}/login.js HTTP/1.1\r\nHost: {addr}\r\nIf-None-Match: {etag}"),
            "",
        );
        assert_eq!(status, 304, "{revalidated}");
        assert!(revalidated.contains("etag: "), "{revalidated}");

        // Signed-out font requests must still return 401 even with If-None-Match.
        let (status, font_reply) = send(
            addr,
            &format!("GET /{ENTRY}/api/font/0 HTTP/1.1\r\nHost: {addr}\r\nIf-None-Match: *"),
            "",
        );
        assert_eq!(status, 401, "{font_reply}");
    }

    #[test]
    fn large_api_replies_compress_only_when_accepted() {
        let server = start();
        let addr = server.listening[0];
        let cookie = signed_in_cookie(addr, "right");
        let large = json!({ "method": "echo", "params": "a".repeat(4096) }).to_string();

        let (status, plain) = post(addr, "/api/call", &format!("\r\nCookie: {cookie}"), &large);
        assert_eq!(status, 200);
        assert!(
            !plain
                .to_ascii_lowercase()
                .contains("content-encoding: gzip"),
            "{plain}"
        );

        let (status, compressed) = post(
            addr,
            "/api/call",
            &format!("\r\nCookie: {cookie}\r\nAccept-Encoding: gzip"),
            &large,
        );
        assert_eq!(status, 200);
        assert!(
            compressed
                .to_ascii_lowercase()
                .contains("content-encoding: gzip"),
            "{compressed}"
        );
    }

    #[test]
    fn relayed_loopback_connections_cap_at_remote_limit() {
        let server = start_seeing(|_, _| true);
        let addr = server.listening[0];
        let mut held = Vec::new();
        for _ in 0..24 {
            held.push(std::net::TcpStream::connect(addr).unwrap());
        }
        let mut rejected = false;
        for _ in 0..40 {
            let text = exchange(
                addr,
                &format!("GET /{ENTRY}/api/session HTTP/1.1\r\nHost: {addr}"),
                "",
            );
            if text.is_empty() {
                rejected = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        assert!(
            rejected,
            "25th relayed loopback connection should be refused"
        );
        drop(held);
    }
}
