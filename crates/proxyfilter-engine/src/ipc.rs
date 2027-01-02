//! Transport for the cross-session control channel.
//!
//! * Windows: a named pipe `\\.\pipe\ProxyFilterGUI-<hash of data dir>` with an
//!   explicit DACL (SYSTEM, Administrators, owning user), remote clients
//!   rejected and `FILE_FLAG_FIRST_PIPE_INSTANCE` so nobody can squat the name.
//! * Unix: a socket `proxyfilter.sock` in the data directory (mode 0600, parent
//!   directory checked, stale sockets detected, peer uid checked on both ends).
//!
//! One request and one response per connection; see
//! [`proxyfilter_core::ipc`] for the wire format.

use proxyfilter_core::ipc::{
    self as proto, codes, ErrorKind, ProtocolError, Reply, Request, Response,
};
use std::ffi::OsString;
use std::io;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

#[cfg(unix)]
mod unix;
#[cfg(unix)]
use unix as imp;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows as imp;

/// Longest usable socket path (`sun_path` is 104 bytes on macOS, 108 on Linux).
#[cfg_attr(not(unix), allow(dead_code))]
const MAX_SOCKET_PATH: usize = 100;

/// Runs one decoded request. Must not block for unbounded time.
pub type Handler = Arc<dyn Fn(Request) -> Response + Send + Sync>;

/// Runs one raw length-prefixed request frame and returns the response frame.
pub type RawHandler = Arc<dyn Fn(&[u8]) -> Vec<u8> + Send + Sync>;

#[derive(Clone)]
pub(super) enum Dispatch {
    Protocol(Handler),
    Raw {
        handler: RawHandler,
        max_frame: usize,
    },
}

#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// Time a client has to deliver its request.
    pub read: Duration,
    /// Time a client has to accept the response.
    pub write: Duration,
    pub max_workers: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            read: Duration::from_secs(5),
            write: Duration::from_secs(10),
            max_workers: 16,
        }
    }
}

#[derive(Debug)]
pub enum ClientError {
    /// Nothing is listening for this data directory.
    Unreachable,
    /// The other end is not the same user, SYSTEM or root.
    Rejected,
    Protocol(ProtocolError),
}

impl ClientError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::Unreachable => codes::UNREACHABLE,
            Self::Rejected => codes::PEER_REJECTED,
            Self::Protocol(error) => error.code(),
        }
    }
}

impl From<ProtocolError> for ClientError {
    fn from(error: ProtocolError) -> Self {
        Self::Protocol(error)
    }
}

/// Where a background instance for one data directory listens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoint {
    name: OsString,
}

impl Endpoint {
    /// Unix socket path or full pipe name, used verbatim. For tests and tools.
    pub fn raw(name: impl Into<OsString>) -> Self {
        Self { name: name.into() }
    }

    pub fn for_data_dir(data_dir: &Path) -> io::Result<Self> {
        let tag = proto::endpoint_tag(data_dir);
        #[cfg(windows)]
        {
            Ok(Self::raw(proto::pipe_name(&tag)))
        }
        #[cfg(not(windows))]
        {
            let runtime = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from);
            socket_path(data_dir, runtime.as_deref(), &tag)
                .map(Self::raw)
                .ok_or_else(|| {
                    io::Error::new(io::ErrorKind::InvalidInput, "socket path is too long")
                })
        }
    }

    /// Where a boot service on Linux or macOS listens. Root cannot safely bind
    /// inside the user's data folder, so it uses a runtime folder only root can
    /// change. `None` on Windows, where every instance has the same pipe name.
    pub fn for_service(data_dir: &Path) -> Option<Self> {
        #[cfg(target_os = "linux")]
        let root = Some("/run/proxyfiltergui");
        #[cfg(target_os = "macos")]
        let root = Some("/var/run/proxyfiltergui");
        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        let root: Option<&str> = None;
        root.map(|root| Self::raw(format!("{root}/{}.sock", proto::endpoint_tag(data_dir))))
    }

    pub fn name(&self) -> &std::ffi::OsStr {
        &self.name
    }
}

/// `<data_dir>/proxyfilter.sock`, or a short per-user fallback when the data
/// directory path would not fit into `sun_path`.
#[cfg_attr(not(unix), allow(dead_code))]
fn socket_path(data_dir: &Path, runtime_dir: Option<&Path>, tag: &str) -> Option<PathBuf> {
    let direct = data_dir.join("proxyfilter.sock");
    if direct.as_os_str().len() <= MAX_SOCKET_PATH {
        return Some(direct);
    }
    let runtime = runtime_dir.filter(|dir| dir.is_absolute())?;
    let fallback = runtime.join(format!("proxyfilter-{tag}.sock"));
    (fallback.as_os_str().len() <= MAX_SOCKET_PATH).then_some(fallback)
}

/// A running server. Dropping it stops accepting and removes the endpoint.
pub struct IpcServer {
    endpoint: Endpoint,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl IpcServer {
    pub fn start(endpoint: Endpoint, handler: Handler) -> io::Result<Self> {
        Self::start_with(endpoint, handler, Limits::default())
    }

    /// Binds synchronously, so a squatted or unsafe endpoint is reported here.
    pub fn start_with(endpoint: Endpoint, handler: Handler, limits: Limits) -> io::Result<Self> {
        let stop = Arc::new(AtomicBool::new(false));
        let thread = imp::spawn_server(
            &endpoint,
            Arc::clone(&stop),
            Dispatch::Protocol(handler),
            limits,
            None,
        )?;
        Ok(Self {
            endpoint,
            stop,
            thread: Some(thread),
        })
    }

    /// Starts an owner-only raw framed server reusing the same hardened Named
    /// Pipe (SDDL + first-instance) or Unix socket (0600 + peer UID) transport.
    pub fn start_raw(
        endpoint: Endpoint,
        handler: RawHandler,
        max_frame: usize,
        limits: Limits,
    ) -> io::Result<Self> {
        let stop = Arc::new(AtomicBool::new(false));
        let thread = imp::spawn_server(
            &endpoint,
            Arc::clone(&stop),
            Dispatch::Raw { handler, max_frame },
            limits,
            None,
        )?;
        Ok(Self {
            endpoint,
            stop,
            thread: Some(thread),
        })
    }

    /// A server with more rights than the desktop user, such as the boot
    /// service, that also serves the user who owns `data_dir`.
    pub fn start_for_owner(
        endpoint: Endpoint,
        handler: Handler,
        data_dir: &Path,
    ) -> io::Result<Self> {
        let stop = Arc::new(AtomicBool::new(false));
        let owner = imp::folder_owner(data_dir);
        let thread = imp::spawn_server(
            &endpoint,
            Arc::clone(&stop),
            Dispatch::Protocol(handler),
            Limits::default(),
            owner,
        )?;
        Ok(Self {
            endpoint,
            stop,
            thread: Some(thread),
        })
    }

    pub fn endpoint(&self) -> &Endpoint {
        &self.endpoint
    }
}

impl Drop for IpcServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        imp::wake(&self.endpoint);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        imp::cleanup(&self.endpoint);
    }
}

/// One request, one response. `timeout` covers the whole exchange.
pub fn call(
    endpoint: &Endpoint,
    request: &Request,
    timeout: Duration,
) -> Result<Response, ClientError> {
    let mut conn = imp::connect(endpoint, timeout)?;
    conn.arm(timeout);
    exchange(&mut conn, &proto::encode_request(request))
}

/// Sends an already encoded frame body. Lets tests speak a wrong protocol.
pub fn call_raw(
    endpoint: &Endpoint,
    payload: &[u8],
    timeout: Duration,
) -> Result<Response, ClientError> {
    let mut conn = imp::connect(endpoint, timeout)?;
    conn.arm(timeout);
    exchange(&mut conn, payload)
}

/// Sends a raw length-prefixed frame and returns the raw response frame.
pub fn call_raw_bytes(
    endpoint: &Endpoint,
    payload: &[u8],
    max_frame: usize,
    timeout: Duration,
) -> Result<Vec<u8>, ClientError> {
    let mut conn = imp::connect(endpoint, timeout)?;
    conn.arm(timeout);
    proto::write_frame(&mut conn, payload, max_frame)?;
    Ok(proto::read_frame(&mut conn, max_frame)?)
}

fn exchange(conn: &mut imp::Conn, payload: &[u8]) -> Result<Response, ClientError> {
    proto::write_frame(conn, payload, proto::MAX_REQUEST_BYTES)?;
    let bytes = proto::read_frame(conn, proto::MAX_RESPONSE_BYTES)?;
    Ok(proto::decode_response(&bytes)?)
}

/// True when some instance answers a ping for this endpoint.
pub fn is_reachable(endpoint: &Endpoint, timeout: Duration) -> bool {
    matches!(
        call(endpoint, &Request::Ping, timeout),
        Ok(Response {
            body: proto::ResponseBody::Ok {
                data: Reply::Pong { .. }
            },
            ..
        })
    )
}

/// Counts running workers and refuses new ones past the cap.
struct WorkerSlot(Arc<AtomicUsize>);

impl WorkerSlot {
    fn acquire(counter: &Arc<AtomicUsize>, max: usize) -> Option<Self> {
        if counter.fetch_add(1, Ordering::AcqRel) >= max {
            counter.fetch_sub(1, Ordering::AcqRel);
            return None;
        }
        Some(Self(Arc::clone(counter)))
    }
}

impl Drop for WorkerSlot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

fn serve_connection(conn: &mut imp::Conn, dispatch: &Dispatch, limits: Limits) {
    match dispatch {
        Dispatch::Protocol(handler) => {
            conn.arm(limits.read);
            let response = match proto::read_frame(conn, proto::MAX_REQUEST_BYTES)
                .and_then(|bytes| proto::decode_request(&bytes))
            {
                Ok(request) => {
                    conn.disarm();
                    catch_unwind(AssertUnwindSafe(|| handler(request))).unwrap_or_else(|_| {
                        Response::error(codes::COMMAND_FAILED, ErrorKind::Failed)
                    })
                }
                Err(ProtocolError::Closed) => return,
                Err(error) => error.to_response(),
            };
            let mut bytes = proto::encode_response(&response);
            if bytes.len() > proto::MAX_RESPONSE_BYTES {
                bytes = proto::encode_response(&Response::error(
                    codes::COMMAND_FAILED,
                    ErrorKind::Failed,
                ));
            }
            conn.arm(limits.write);
            let _ = proto::write_frame(conn, &bytes, proto::MAX_RESPONSE_BYTES);
            conn.finish();
        }
        Dispatch::Raw { handler, max_frame } => {
            let max_frame = *max_frame;
            conn.arm(limits.read);
            let bytes = match proto::read_frame(conn, max_frame) {
                Ok(req) => {
                    conn.disarm();
                    catch_unwind(AssertUnwindSafe(|| handler(&req))).unwrap_or_default()
                }
                Err(_) => return,
            };
            if bytes.is_empty() || bytes.len() > max_frame {
                conn.finish();
                return;
            }
            conn.arm(limits.write);
            let _ = proto::write_frame(conn, &bytes, max_frame);
            conn.finish();
        }
    }
}

fn busy_response() -> Vec<u8> {
    proto::encode_response(&Response::error(codes::SERVER_BUSY, ErrorKind::Busy))
}

#[cfg(test)]
mod tests {
    use super::*;
    use proxyfilter_core::ipc::{ResponseBody, PROTOCOL_VERSION};
    use std::io::Write;
    use std::sync::atomic::AtomicU32;

    static NEXT: AtomicU32 = AtomicU32::new(0);

    /// Unique endpoint; the directory (if any) lives as long as the guard.
    pub(super) struct TestEndpoint {
        pub(super) endpoint: Endpoint,
        #[cfg_attr(not(unix), allow(dead_code))]
        pub(super) dir: tempfile::TempDir,
    }

    pub(super) fn test_endpoint() -> TestEndpoint {
        let dir = tempfile::Builder::new()
            .prefix("pfipc")
            .tempdir_in(short_base())
            .unwrap();
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        #[cfg(windows)]
        let name = format!(
            r"\\.\pipe\ProxyFilterGUI-test-{}-{n}-{}",
            std::process::id(),
            proto::endpoint_tag(dir.path())
        );
        #[cfg(not(windows))]
        let name = {
            let _ = n;
            dir.path().join("t.sock").into_os_string()
        };
        TestEndpoint {
            endpoint: Endpoint::raw(name),
            dir,
        }
    }

    /// Unix socket paths must stay short; macOS temp dirs are long.
    fn short_base() -> PathBuf {
        #[cfg(unix)]
        {
            PathBuf::from("/tmp")
        }
        #[cfg(not(unix))]
        {
            std::env::temp_dir()
        }
    }

    fn echo() -> Handler {
        Arc::new(|request| match request {
            Request::Ping => Response::ok(Reply::Pong {
                protocol: PROTOCOL_VERSION,
            }),
            Request::Shutdown => Response::ok(Reply::Ack),
            Request::SwitchProfile { id } => Response::ok(Reply::Profiles {
                active: Some(id),
                profiles: Vec::new(),
            }),
            _ => Response::error(codes::COMMAND_FAILED, ErrorKind::Failed),
        })
    }

    fn quick() -> Limits {
        Limits {
            read: Duration::from_millis(300),
            write: Duration::from_millis(300),
            max_workers: 16,
        }
    }

    const WAIT: Duration = Duration::from_secs(5);

    #[test]
    fn request_and_response_round_trip() {
        let t = test_endpoint();
        let _server = IpcServer::start(t.endpoint.clone(), echo()).unwrap();
        let reply = call(&t.endpoint, &Request::Ping, WAIT).unwrap();
        assert_eq!(
            reply.body,
            ResponseBody::Ok {
                data: Reply::Pong {
                    protocol: PROTOCOL_VERSION
                }
            }
        );
        let reply = call(
            &t.endpoint,
            &Request::SwitchProfile { id: "x".into() },
            WAIT,
        )
        .unwrap();
        assert!(matches!(
            reply.body,
            ResponseBody::Ok {
                data: Reply::Profiles { .. }
            }
        ));
        assert!(is_reachable(&t.endpoint, WAIT));
    }

    #[test]
    fn nobody_listening_is_unreachable() {
        let t = test_endpoint();
        assert!(matches!(
            call(&t.endpoint, &Request::Ping, WAIT),
            Err(ClientError::Unreachable)
        ));
        assert!(!is_reachable(&t.endpoint, WAIT));
    }

    #[test]
    fn dropping_the_server_closes_the_endpoint() {
        let t = test_endpoint();
        let server = IpcServer::start(t.endpoint.clone(), echo()).unwrap();
        assert!(is_reachable(&t.endpoint, WAIT));
        drop(server);
        assert!(!is_reachable(&t.endpoint, WAIT));
    }

    #[test]
    fn concurrent_clients_all_get_answers() {
        let t = test_endpoint();
        let _server = IpcServer::start(t.endpoint.clone(), echo()).unwrap();
        let threads: Vec<_> = (0..12)
            .map(|i| {
                let endpoint = t.endpoint.clone();
                std::thread::spawn(move || {
                    let id = format!("p{i}");
                    let reply =
                        call(&endpoint, &Request::SwitchProfile { id: id.clone() }, WAIT).unwrap();
                    match reply.body {
                        ResponseBody::Ok {
                            data: Reply::Profiles { active, .. },
                        } => assert_eq!(active.as_deref(), Some(id.as_str())),
                        other => panic!("unexpected {other:?}"),
                    }
                })
            })
            .collect();
        for thread in threads {
            thread.join().unwrap();
        }
    }

    #[test]
    fn a_future_protocol_version_gets_a_version_error() {
        let t = test_endpoint();
        let _server = IpcServer::start(t.endpoint.clone(), echo()).unwrap();
        let reply = call_raw(&t.endpoint, br#"{"v":99,"cmd":"ping"}"#, WAIT).unwrap();
        assert_eq!(
            reply.body,
            ResponseBody::Error {
                code: codes::VERSION.into(),
                kind: ErrorKind::Unsupported
            }
        );
    }

    #[test]
    fn garbage_gets_a_bad_request_and_the_server_survives() {
        let t = test_endpoint();
        let _server = IpcServer::start(t.endpoint.clone(), echo()).unwrap();
        let reply = call_raw(&t.endpoint, b"{ definitely not json", WAIT).unwrap();
        assert_eq!(
            reply.body,
            ResponseBody::Error {
                code: codes::BAD_REQUEST.into(),
                kind: ErrorKind::BadRequest
            }
        );
        let reply = call_raw(&t.endpoint, br#"{"v":1,"cmd":"rm_rf"}"#, WAIT).unwrap();
        assert!(matches!(reply.body, ResponseBody::Error { .. }));
        assert!(is_reachable(&t.endpoint, WAIT));
    }

    #[test]
    fn an_oversized_declared_frame_is_refused_without_reading_it() {
        let t = test_endpoint();
        let _server = IpcServer::start(t.endpoint.clone(), echo()).unwrap();
        let mut conn = imp::connect(&t.endpoint, WAIT).unwrap();
        conn.arm(WAIT);
        conn.write_all(&u32::MAX.to_be_bytes()).unwrap();
        let bytes = proto::read_frame(&mut conn, proto::MAX_RESPONSE_BYTES).unwrap();
        let reply = proto::decode_response(&bytes).unwrap();
        assert_eq!(
            reply.body,
            ResponseBody::Error {
                code: codes::OVERSIZE.into(),
                kind: ErrorKind::BadRequest
            }
        );
        assert!(is_reachable(&t.endpoint, WAIT));
    }

    #[test]
    fn a_silent_client_cannot_hold_a_worker_forever() {
        let t = test_endpoint();
        let _server = IpcServer::start_with(t.endpoint.clone(), echo(), quick()).unwrap();
        let mut idle = imp::connect(&t.endpoint, WAIT).unwrap();
        idle.arm(WAIT);
        // Send half a prefix and stall; the server must give up and answer.
        idle.write_all(&[0, 0]).unwrap();
        let bytes = proto::read_frame(&mut idle, proto::MAX_RESPONSE_BYTES).unwrap();
        let reply = proto::decode_response(&bytes).unwrap();
        assert!(matches!(reply.body, ResponseBody::Error { .. }));
        assert!(is_reachable(&t.endpoint, WAIT));
    }

    #[test]
    fn a_client_that_hangs_up_mid_frame_is_harmless() {
        let t = test_endpoint();
        let _server = IpcServer::start_with(t.endpoint.clone(), echo(), quick()).unwrap();
        {
            let mut conn = imp::connect(&t.endpoint, WAIT).unwrap();
            conn.arm(WAIT);
            conn.write_all(&100u32.to_be_bytes()).unwrap();
            conn.write_all(b"{\"v\":1").unwrap();
        }
        assert!(is_reachable(&t.endpoint, WAIT));
    }

    #[test]
    fn a_panicking_handler_is_reported_not_fatal() {
        let t = test_endpoint();
        let handler: Handler = Arc::new(|request| match request {
            Request::Ping => Response::ok(Reply::Pong { protocol: 1 }),
            _ => panic!("handler bug"),
        });
        let _server = IpcServer::start(t.endpoint.clone(), handler).unwrap();
        let reply = call(&t.endpoint, &Request::Status, WAIT).unwrap();
        assert!(matches!(reply.body, ResponseBody::Error { .. }));
        assert!(is_reachable(&t.endpoint, WAIT));
    }

    #[test]
    fn connections_past_the_worker_cap_are_told_to_retry() {
        let t = test_endpoint();
        let started = Arc::new(AtomicBool::new(false));
        let release = Arc::new(AtomicBool::new(false));
        let (s, r) = (Arc::clone(&started), Arc::clone(&release));
        let handler: Handler = Arc::new(move |_| {
            s.store(true, Ordering::Release);
            while !r.load(Ordering::Acquire) {
                std::thread::sleep(Duration::from_millis(10));
            }
            Response::ok(Reply::Ack)
        });
        let limits = Limits {
            max_workers: 1,
            ..quick()
        };
        let _server = IpcServer::start_with(t.endpoint.clone(), handler, limits).unwrap();
        let endpoint = t.endpoint.clone();
        let blocked = std::thread::spawn(move || call(&endpoint, &Request::Ping, WAIT));
        while !started.load(Ordering::Acquire) {
            std::thread::sleep(Duration::from_millis(10));
        }
        let reply = call(&t.endpoint, &Request::Ping, WAIT).unwrap();
        assert_eq!(
            reply.body,
            ResponseBody::Error {
                code: codes::SERVER_BUSY.into(),
                kind: ErrorKind::Busy
            }
        );
        release.store(true, Ordering::Release);
        assert!(matches!(
            blocked.join().unwrap().unwrap().body,
            ResponseBody::Ok { .. }
        ));
    }

    #[cfg(unix)]
    #[test]
    fn long_data_dirs_fall_back_to_the_runtime_dir() {
        let short = Path::new("/d");
        assert_eq!(
            socket_path(short, None, "ab"),
            Some(PathBuf::from("/d").join("proxyfilter.sock"))
        );
        let long = PathBuf::from(format!("/{}", "x".repeat(120)));
        assert_eq!(socket_path(&long, None, "ab"), None);
        assert_eq!(socket_path(&long, Some(Path::new("relative")), "ab"), None);
        assert_eq!(
            socket_path(&long, Some(Path::new("/run/user/1000")), "ab"),
            Some(PathBuf::from("/run/user/1000").join("proxyfilter-ab.sock"))
        );
    }

    #[test]
    fn endpoint_for_a_data_dir_is_deterministic() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(
            Endpoint::for_data_dir(dir.path()).unwrap(),
            Endpoint::for_data_dir(dir.path()).unwrap()
        );
    }
}
