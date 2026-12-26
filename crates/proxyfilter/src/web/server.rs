//! The HTTP side of the web console: its sockets, its files and sign-in.
//!
//! It runs on a thread and runtime of its own, so a call into the core can
//! block without stalling the proxy. Calls run on the blocking pool.

use super::auth::{host_allowed, Refused, Sessions};
use super::{assets, Api};
use http_body_util::{BodyExt, Full, Limited};
use hyper::body::{Bytes, Incoming};
use hyper::header::{self, HeaderValue};
use hyper::service::service_fn;
use hyper::{Method, Request, Response, StatusCode};
use hyper_util::rt::{TokioIo, TokioTimer};
use serde_json::{json, Value};
use std::convert::Infallible;
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::{watch, Semaphore};

const MAX_CONNECTIONS: usize = 64;
const MAX_BODY: usize = 4 * 1024 * 1024;
const HEADER_TIMEOUT: Duration = Duration::from_secs(15);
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
}

impl Server {
    pub(crate) fn start(
        wanted: &[SocketAddr],
        sessions: Arc<Sessions>,
        api: Arc<dyn Api>,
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
            let shared = Arc::new(Shared { sessions, api });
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
    let slots = Arc::new(Semaphore::new(MAX_CONNECTIONS));
    for socket in sockets {
        let Ok(socket) = tokio::net::TcpListener::from_std(socket) else {
            continue;
        };
        let shared = shared.clone();
        let slots = slots.clone();
        tokio::spawn(async move {
            loop {
                let Ok(slot) = slots.clone().acquire_owned().await else {
                    return;
                };
                let Ok((stream, peer)) = socket.accept().await else {
                    // Out of file handles, or the adapter went away.
                    tokio::time::sleep(Duration::from_millis(200)).await;
                    continue;
                };
                let shared = shared.clone();
                tokio::spawn(async move {
                    let service = service_fn(move |request| {
                        let shared = shared.clone();
                        async move { Ok::<_, Infallible>(respond(&shared, peer.ip(), request).await) }
                    });
                    let _ = hyper::server::conn::http1::Builder::new()
                        .timer(TokioTimer::new())
                        .header_read_timeout(HEADER_TIMEOUT)
                        .serve_connection(TokioIo::new(stream), service)
                        .await;
                    drop(slot);
                });
            }
        });
    }
    let _ = stopped.wait_for(|stop| *stop).await;
}

type Answer = Response<Full<Bytes>>;

fn answer(status: StatusCode, content_type: &'static str, body: impl Into<Bytes>) -> Answer {
    let mut response = Response::new(Full::new(body.into()));
    *response.status_mut() = status;
    let headers = response.headers_mut();
    for (name, value) in [
        (header::CONTENT_TYPE, content_type),
        (header::CACHE_CONTROL, "no-store"),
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
    response
}

fn reply(status: StatusCode, body: &Value) -> Answer {
    answer(status, "application/json", body.to_string())
}

fn refuse(status: StatusCode, error: &str) -> Answer {
    reply(status, &json!({ "error": error }))
}

fn font_answer(path: &str) -> Answer {
    let found = super::fonts::installed();
    if path == "/api/fonts" {
        return reply(StatusCode::OK, &json!(found.len()));
    }
    path.strip_prefix("/api/font/")
        .and_then(|index| found.get(index.parse::<usize>().ok()?))
        .and_then(|file| std::fs::read(file).ok())
        .map_or_else(
            || refuse(StatusCode::NOT_FOUND, "not_found"),
            |body| answer(StatusCode::OK, "font/ttf", body),
        )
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

fn session<'a>(request: &'a Request<Incoming>, name: &str) -> Option<&'a str> {
    header_text(request, "cookie")?
        .split(';')
        .filter_map(|pair| pair.trim().split_once('='))
        .find(|(key, _)| *key == name)
        .map(|(_, value)| value)
}

async fn respond(shared: &Arc<Shared>, peer: IpAddr, request: Request<Incoming>) -> Answer {
    let Some(host) = header_text(&request, "host").map(str::to_owned) else {
        return refuse(StatusCode::BAD_REQUEST, "host");
    };
    if !host_allowed(&host) {
        return refuse(StatusCode::MISDIRECTED_REQUEST, "host");
    }
    let path = request.uri().path().to_owned();
    let cookie = cookie_name(&host);
    let signed_in = session(&request, &cookie).is_some_and(|id| shared.sessions.valid(id));
    if request.method() == Method::GET {
        if path == "/api/session" {
            return reply(
                StatusCode::OK,
                &json!({
                    "signedIn": signed_in,
                    "app": assets::has_app(),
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
            return font_answer(&path);
        }
        if let Some((content_type, body)) = assets::packed(&path) {
            let mut response = answer(StatusCode::OK, content_type, body);
            response
                .headers_mut()
                .insert(header::CONTENT_ENCODING, HeaderValue::from_static("gzip"));
            return response;
        }
        return match assets::asset(&path) {
            Some((content_type, body)) => answer(StatusCode::OK, content_type, body),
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
    if path != "/api/login" && !signed_in {
        return refuse(StatusCode::UNAUTHORIZED, "signed_out");
    }
    let current = session(&request, &cookie).map(str::to_owned);
    let Ok(body) = Limited::new(request.into_body(), MAX_BODY).collect().await else {
        return refuse(StatusCode::PAYLOAD_TOO_LARGE, "body");
    };
    let Ok(body) = serde_json::from_slice::<Value>(&body.to_bytes()) else {
        return refuse(StatusCode::BAD_REQUEST, "json");
    };
    match path.as_str() {
        "/api/login" => {
            let token = body["token"].as_str().unwrap_or_default().trim();
            match shared.sessions.login(peer, token, Instant::now()) {
                Ok(id) => {
                    let mut response = reply(StatusCode::OK, &json!({ "signedIn": true }));
                    if let Ok(value) = HeaderValue::from_str(&format!(
                        "{cookie}={id}; HttpOnly; SameSite=Strict; Path=/; Max-Age=2592000"
                    )) {
                        response.headers_mut().insert(header::SET_COOKIE, value);
                    }
                    response
                }
                Err(Refused::Wrong) => refuse(StatusCode::UNAUTHORIZED, "token"),
                Err(Refused::Wait(seconds)) => reply(
                    StatusCode::TOO_MANY_REQUESTS,
                    &json!({ "error": "wait", "seconds": seconds }),
                ),
            }
        }
        "/api/logout" => {
            if let Some(id) = current {
                shared.sessions.logout(&id);
            }
            reply(StatusCode::OK, &json!({ "signedIn": false }))
        }
        "/api/call" => {
            let Some(method) = body["method"].as_str().map(str::to_owned) else {
                return refuse(StatusCode::BAD_REQUEST, "method");
            };
            let params = body.get("params").cloned().unwrap_or(Value::Null);
            let api = shared.api.clone();
            let local = peer.is_loopback();
            match tokio::task::spawn_blocking(move || api.call(&method, params, local)).await {
                Ok(Some(result)) => reply(StatusCode::OK, &result),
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
    use std::io::{Read, Write};

    struct Echo;

    impl Api for Echo {
        fn call(&self, method: &str, params: Value, _: bool) -> Option<Value> {
            (method == "echo").then(|| json!({ "result": params }))
        }
    }

    fn start() -> Server {
        let sessions = Arc::new(Sessions::default());
        sessions.set_token("right");
        Server::start(&["127.0.0.1:0".parse().unwrap()], sessions, Arc::new(Echo)).unwrap()
    }

    fn send(addr: SocketAddr, head: &str, body: &str) -> (u16, String) {
        let mut stream = std::net::TcpStream::connect(addr).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        // In one piece: `write!` on a socket sends the body separately, and a
        // server that answers from the head alone then closes with it unread,
        // which resets the connection on macOS.
        let request = format!(
            "{head}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        stream.write_all(request.as_bytes()).unwrap();
        let mut text = String::new();
        stream.read_to_string(&mut text).unwrap();
        (text[9..12].parse().unwrap(), text)
    }

    fn post(addr: SocketAddr, path: &str, extra: &str, body: &str) -> (u16, String) {
        send(
            addr,
            &format!("POST {path} HTTP/1.1\r\nHost: {addr}\r\nX-ProxyFilter: 1{extra}"),
            body,
        )
    }

    fn signed_in_cookie(addr: SocketAddr) -> String {
        let (status, text) = post(addr, "/api/login", "", r#"{"token":"right"}"#);
        assert_eq!(status, 200, "{text}");
        let line = text
            .lines()
            .find_map(|line| line.strip_prefix("set-cookie: "))
            .unwrap();
        assert!(line.contains("HttpOnly") && line.contains("SameSite=Strict"));
        line.split(';').next().unwrap().to_owned()
    }

    const CALL: &str = r#"{"method":"echo","params":7}"#;

    #[test]
    fn calls_need_a_signed_in_browser() {
        let server = start();
        let addr = server.listening[0];
        assert_eq!(post(addr, "/api/call", "", CALL).0, 401);
        assert_eq!(post(addr, "/api/login", "", r#"{"token":"no"}"#).0, 401);
        let cookie = format!("\r\nCookie: {}", signed_in_cookie(addr));
        let (status, text) = post(addr, "/api/call", &cookie, CALL);
        assert_eq!(status, 200);
        assert!(text.ends_with(r#"{"result":7}"#), "{text}");
        assert_eq!(post(addr, "/api/logout", &cookie, "{}").0, 200);
        assert_eq!(post(addr, "/api/call", &cookie, CALL).0, 401);
    }

    #[test]
    fn another_site_cannot_use_the_browser() {
        let server = start();
        let addr = server.listening[0];
        let cookie = signed_in_cookie(addr);
        // A form or a simple request has no custom header.
        let head = format!("POST /api/call HTTP/1.1\r\nHost: {addr}\r\nCookie: {cookie}");
        assert_eq!(send(addr, &head, CALL).0, 403);
        let foreign = format!("\r\nCookie: {cookie}\r\nOrigin: http://evil.example");
        assert_eq!(post(addr, "/api/call", &foreign, CALL).0, 403);
        let own = format!("\r\nCookie: {cookie}\r\nOrigin: http://{addr}");
        assert_eq!(post(addr, "/api/call", &own, CALL).0, 200);
        // A rebound domain name reaches the socket with its own Host.
        let head = "GET / HTTP/1.1\r\nHost: evil.example";
        assert_eq!(send(addr, head, "").0, 421);
        let preflight = format!("OPTIONS /api/call HTTP/1.1\r\nHost: {addr}");
        assert_eq!(send(addr, &preflight, "").0, 405);
    }

    #[test]
    fn the_sign_in_page_is_served_and_nothing_else_is_found() {
        let server = start();
        let addr = server.listening[0];
        let get = |path: &str| send(addr, &format!("GET {path} HTTP/1.1\r\nHost: {addr}"), "");
        let (status, text) = get("/");
        assert_eq!(status, 200);
        assert!(text.contains("content-security-policy"), "{text}");
        assert!(text.contains("<form"));
        assert_eq!(get("/login.js").0, 200);
        assert!(get("/api/session").1.contains(r#""signedIn":false"#));
        assert_eq!(get("/../web.json").0, 404);
        assert_eq!(get("/web.json").0, 404);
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
}
