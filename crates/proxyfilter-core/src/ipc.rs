//! Versioned control protocol between the desktop GUI and a background
//! instance (`--headless` / `--service`).
//!
//! Wire format: a 4-byte big-endian length followed by that many bytes of
//! UTF-8 JSON. One request and one response per connection. Every message
//! carries `"v"`, the protocol version. The command set is closed: nothing a
//! client sends is ever executed, interpreted as a path or used as a command
//! line, and no response contains credentials, node addresses or config text.

use crate::{ConnectionRecord, EngineMode, MemoryLogEntry};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::io::{self, Read, Write};
use std::path::Path;

pub const PROTOCOL_VERSION: u32 = 1;
/// Requests are tiny; a larger frame is hostile or corrupt.
pub const MAX_REQUEST_BYTES: usize = 16 * 1024;
pub const MAX_RESPONSE_BYTES: usize = 4 * 1024 * 1024;
pub const MAX_LOG_ENTRIES: usize = 1000;
pub const MAX_CONNECTION_RECORDS: usize = 1000;
pub const DEFAULT_LIST_LIMIT: usize = 200;

/// Stable diagnostic codes of the IPC family.
pub mod codes {
    pub const UNREACHABLE: &str = "PF5201";
    pub const TIMEOUT: &str = "PF5202";
    pub const PROTOCOL: &str = "PF5203";
    pub const VERSION: &str = "PF5204";
    pub const PEER_REJECTED: &str = "PF5205";
    pub const OVERSIZE: &str = "PF5206";
    pub const COMMAND_FAILED: &str = "PF5210";
    pub const BAD_REQUEST: &str = "PF5211";
    pub const SERVER_BUSY: &str = "PF5212";
    pub const BIND_FAILED: &str = "PF5213";
}

fn default_limit() -> usize {
    DEFAULT_LIST_LIMIT
}

/// The closed set of commands.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum Request {
    Ping,
    Version,
    Status,
    StartListener,
    StopListener,
    RestartListener,
    ReloadConfig,
    SwitchEngine {
        engine: EngineMode,
    },
    SwitchProfile {
        id: String,
    },
    ListProfiles,
    LogTail {
        #[serde(default = "default_limit")]
        limit: usize,
    },
    Connections {
        #[serde(default = "default_limit")]
        limit: usize,
    },
    RuleHits,
    Shutdown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunMode {
    Headless,
    Service,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ListenerState {
    Stopped,
    Running,
    Degraded,
    StubReady,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EngineBrief {
    pub mode: EngineMode,
    pub name: String,
    pub runnable: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StatusReport {
    pub app_version: String,
    pub protocol: u32,
    pub run_mode: RunMode,
    pub engine: EngineMode,
    pub listener: ListenerState,
    pub uptime_secs: u64,
    pub config_revision: u64,
    pub active_profile: Option<String>,
    /// Stable PF code of the last listener failure; never free-form text.
    pub last_error: Option<String>,
    pub active_connections: u64,
    pub total_connections: u64,
    pub blocked_connections: u64,
    pub error_connections: u64,
    pub total_up_bytes: u64,
    pub total_down_bytes: u64,
    pub daemon_rss_kb: u64,
    pub busy: bool,
    pub engines: Vec<EngineBrief>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProfileBrief {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ConnectionsReport {
    pub active: u64,
    pub total: u64,
    pub records: Vec<ConnectionRecord>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuleHitsReport {
    /// Rule id to hit count for the current session.
    pub hits: std::collections::BTreeMap<String, u64>,
    pub default_hits: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Reply {
    Pong {
        protocol: u32,
    },
    Version {
        app_version: String,
        protocol: u32,
    },
    Status(Box<StatusReport>),
    Ack,
    Profiles {
        active: Option<String>,
        profiles: Vec<ProfileBrief>,
    },
    /// Newest entry first.
    Logs {
        entries: Vec<MemoryLogEntry>,
        total_recorded: u64,
    },
    Connections(ConnectionsReport),
    RuleHits(RuleHitsReport),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorKind {
    BadRequest,
    Unsupported,
    Busy,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum ResponseBody {
    Ok { data: Reply },
    Error { code: String, kind: ErrorKind },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Response {
    pub v: u32,
    #[serde(flatten)]
    pub body: ResponseBody,
}

impl Response {
    pub fn ok(data: Reply) -> Self {
        Self {
            v: PROTOCOL_VERSION,
            body: ResponseBody::Ok { data },
        }
    }

    pub fn error(code: impl Into<String>, kind: ErrorKind) -> Self {
        Self {
            v: PROTOCOL_VERSION,
            body: ResponseBody::Error {
                code: code.into(),
                kind,
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ProtocolError {
    #[error("peer closed the connection")]
    Closed,
    #[error("frame ended early")]
    Truncated,
    #[error("frame of {len} bytes exceeds the {max} byte limit")]
    Oversize { len: usize, max: usize },
    #[error("empty frame")]
    Empty,
    #[error("malformed message")]
    BadJson,
    #[error("protocol version {got} is not supported")]
    VersionMismatch { got: u32 },
    #[error("timed out")]
    Timeout,
    #[error("transport error: {0:?}")]
    Io(io::ErrorKind),
}

impl ProtocolError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::Timeout => codes::TIMEOUT,
            Self::VersionMismatch { .. } => codes::VERSION,
            Self::Oversize { .. } => codes::OVERSIZE,
            Self::Closed | Self::Io(_) => codes::UNREACHABLE,
            Self::Truncated | Self::Empty | Self::BadJson => codes::PROTOCOL,
        }
    }

    /// What a server tells a client whose request could not be decoded.
    pub fn to_response(&self) -> Response {
        let kind = match self {
            Self::VersionMismatch { .. } => ErrorKind::Unsupported,
            _ => ErrorKind::BadRequest,
        };
        let code = match self {
            Self::VersionMismatch { .. } => codes::VERSION,
            Self::Oversize { .. } => codes::OVERSIZE,
            _ => codes::BAD_REQUEST,
        };
        Response::error(code, kind)
    }
}

fn io_error(error: io::Error) -> ProtocolError {
    match error.kind() {
        io::ErrorKind::UnexpectedEof => ProtocolError::Truncated,
        io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock => ProtocolError::Timeout,
        kind => ProtocolError::Io(kind),
    }
}

/// Reads one length-prefixed frame. The length is checked before allocating.
pub fn read_frame<R: Read>(reader: &mut R, max: usize) -> Result<Vec<u8>, ProtocolError> {
    let mut prefix = [0u8; 4];
    let mut filled = 0;
    while filled < prefix.len() {
        match reader.read(&mut prefix[filled..]) {
            Ok(0) if filled == 0 => return Err(ProtocolError::Closed),
            Ok(0) => return Err(ProtocolError::Truncated),
            Ok(n) => filled += n,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(io_error(error)),
        }
    }
    let len = u32::from_be_bytes(prefix) as usize;
    if len == 0 {
        return Err(ProtocolError::Empty);
    }
    if len > max {
        return Err(ProtocolError::Oversize { len, max });
    }
    let mut payload = vec![0u8; len];
    reader.read_exact(&mut payload).map_err(io_error)?;
    Ok(payload)
}

pub fn write_frame<W: Write>(
    writer: &mut W,
    payload: &[u8],
    max: usize,
) -> Result<(), ProtocolError> {
    if payload.is_empty() {
        return Err(ProtocolError::Empty);
    }
    if payload.len() > max {
        return Err(ProtocolError::Oversize {
            len: payload.len(),
            max,
        });
    }
    let mut frame = Vec::with_capacity(payload.len() + 4);
    frame.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    frame.extend_from_slice(payload);
    writer.write_all(&frame).map_err(io_error)?;
    writer.flush().map_err(io_error)
}

#[derive(Serialize)]
struct RequestEnvelope<'a> {
    v: u32,
    #[serde(flatten)]
    request: &'a Request,
}

pub fn encode_request(request: &Request) -> Vec<u8> {
    serde_json::to_vec(&RequestEnvelope {
        v: PROTOCOL_VERSION,
        request,
    })
    .expect("requests always serialize")
}

fn version_of(value: &serde_json::Value) -> Result<u32, ProtocolError> {
    value
        .get("v")
        .and_then(serde_json::Value::as_u64)
        .and_then(|v| u32::try_from(v).ok())
        .ok_or(ProtocolError::BadJson)
}

/// Checks the version before the command, so a newer client gets a version
/// error rather than a confusing "unknown command".
pub fn decode_request(bytes: &[u8]) -> Result<Request, ProtocolError> {
    let value: serde_json::Value =
        serde_json::from_slice(bytes).map_err(|_| ProtocolError::BadJson)?;
    let version = version_of(&value)?;
    if version != PROTOCOL_VERSION {
        return Err(ProtocolError::VersionMismatch { got: version });
    }
    serde_json::from_value(value).map_err(|_| ProtocolError::BadJson)
}

pub fn encode_response(response: &Response) -> Vec<u8> {
    serde_json::to_vec(response).expect("responses always serialize")
}

pub fn decode_response(bytes: &[u8]) -> Result<Response, ProtocolError> {
    let value: serde_json::Value =
        serde_json::from_slice(bytes).map_err(|_| ProtocolError::BadJson)?;
    let version = version_of(&value)?;
    if version != PROTOCOL_VERSION {
        return Err(ProtocolError::VersionMismatch { got: version });
    }
    serde_json::from_value(value).map_err(|_| ProtocolError::BadJson)
}

/// 16 hex characters identifying a data directory. Case is folded on
/// Windows, where paths are case-insensitive, so both sides agree even when one
/// side inspects the path before the leaf directory exists on disk.
pub fn endpoint_tag(data_dir: &Path) -> String {
    let text = normalize_endpoint_path(data_dir);
    let digest = Sha256::digest(text.as_bytes());
    digest[..8].iter().map(|b| format!("{b:02x}")).collect()
}

fn normalize_endpoint_path(data_dir: &Path) -> String {
    let abs = std::path::absolute(data_dir).unwrap_or_else(|_| data_dir.to_path_buf());
    let mut tail = Vec::new();
    let mut cursor = abs.as_path();
    let resolved = loop {
        if let Ok(canon) = std::fs::canonicalize(cursor) {
            let mut full = canon;
            for part in tail.into_iter().rev() {
                full.push(part);
            }
            break full;
        }
        match (cursor.file_name(), cursor.parent()) {
            (Some(name), Some(parent)) if parent != cursor => {
                tail.push(name.to_os_string());
                cursor = parent;
            }
            _ => break abs,
        }
    };
    let mut text = resolved.to_string_lossy().into_owned();
    if cfg!(windows) {
        text = text.replace('/', "\\");
        if let Some(unc) = text
            .strip_prefix(r"\\?\UNC\")
            .or_else(|| text.strip_prefix(r"\\?\unc\"))
        {
            text = format!(r"\\{unc}");
        } else if let Some(plain) = text.strip_prefix(r"\\?\") {
            text = plain.to_owned();
        }
        while text.len() > 3 && text.ends_with('\\') {
            text.pop();
        }
        text = text.to_lowercase();
    } else {
        while text.len() > 1 && text.ends_with('/') {
            text.pop();
        }
    }
    text
}

pub fn pipe_name(tag: &str) -> String {
    format!(r"\\.\pipe\ProxyFilterGUI-{tag}")
}

/// Same-user or root may talk to the other side of a Unix socket.
pub fn peer_uid_allowed(peer_uid: u32, own_uid: u32) -> bool {
    peer_uid == own_uid || peer_uid == 0
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn frame(payload: &[u8]) -> Vec<u8> {
        let mut out = (payload.len() as u32).to_be_bytes().to_vec();
        out.extend_from_slice(payload);
        out
    }

    #[test]
    fn every_request_round_trips() {
        for request in [
            Request::Ping,
            Request::Version,
            Request::Status,
            Request::StartListener,
            Request::StopListener,
            Request::RestartListener,
            Request::ReloadConfig,
            Request::SwitchEngine {
                engine: EngineMode::Tun,
            },
            Request::SwitchProfile { id: "work".into() },
            Request::ListProfiles,
            Request::LogTail { limit: 5 },
            Request::Connections { limit: 7 },
            Request::RuleHits,
            Request::Shutdown,
        ] {
            let bytes = encode_request(&request);
            assert_eq!(decode_request(&bytes).unwrap(), request);
        }
    }

    #[test]
    fn limits_default_when_omitted() {
        let request = decode_request(br#"{"v":1,"cmd":"log_tail"}"#).unwrap();
        assert_eq!(
            request,
            Request::LogTail {
                limit: DEFAULT_LIST_LIMIT
            }
        );
    }

    #[test]
    fn responses_round_trip() {
        let responses = [
            Response::ok(Reply::Pong { protocol: 1 }),
            Response::ok(Reply::Ack),
            Response::ok(Reply::Profiles {
                active: Some("a".into()),
                profiles: vec![ProfileBrief {
                    id: "a".into(),
                    name: "A".into(),
                }],
            }),
            Response::error(codes::COMMAND_FAILED, ErrorKind::Failed),
        ];
        for response in responses {
            assert_eq!(
                decode_response(&encode_response(&response)).unwrap(),
                response
            );
        }
    }

    #[test]
    fn frames_round_trip_and_reject_oversize_on_both_sides() {
        let mut wire = Vec::new();
        write_frame(&mut wire, b"{}", 16).unwrap();
        assert_eq!(read_frame(&mut Cursor::new(wire), 16).unwrap(), b"{}");
        assert_eq!(
            write_frame(&mut Vec::new(), &[b'x'; 17], 16),
            Err(ProtocolError::Oversize { len: 17, max: 16 })
        );
        // The declared length alone is enough; no payload is read or allocated.
        let hostile = u32::MAX.to_be_bytes();
        assert!(matches!(
            read_frame(&mut Cursor::new(hostile), MAX_REQUEST_BYTES),
            Err(ProtocolError::Oversize { .. })
        ));
        assert_eq!(
            write_frame(&mut Vec::new(), b"", 16),
            Err(ProtocolError::Empty)
        );
    }

    #[test]
    fn truncated_and_closed_streams_are_distinguished() {
        assert_eq!(
            read_frame(&mut Cursor::new(Vec::new()), 16),
            Err(ProtocolError::Closed)
        );
        assert_eq!(
            read_frame(&mut Cursor::new(vec![0, 0]), 16),
            Err(ProtocolError::Truncated)
        );
        let mut short = frame(b"abcdef");
        short.truncate(7);
        assert_eq!(
            read_frame(&mut Cursor::new(short), 16),
            Err(ProtocolError::Truncated)
        );
        assert_eq!(
            read_frame(&mut Cursor::new(frame(b"")), 16),
            Err(ProtocolError::Empty)
        );
    }

    #[test]
    fn bad_json_and_unknown_commands_are_rejected() {
        for bytes in [
            &b"not json"[..],
            b"[]",
            b"{}",
            br#"{"v":"1","cmd":"ping"}"#,
            br#"{"v":1}"#,
            br#"{"v":1,"cmd":"format_disk"}"#,
            br#"{"v":1,"cmd":"switch_engine","engine":"Nope"}"#,
            br#"{"v":1,"cmd":"switch_profile"}"#,
            b"\xff\xfe",
        ] {
            assert_eq!(
                decode_request(bytes),
                Err(ProtocolError::BadJson),
                "{bytes:?}"
            );
        }
    }

    #[test]
    fn version_mismatch_wins_over_unknown_commands() {
        assert_eq!(
            decode_request(br#"{"v":2,"cmd":"from_the_future"}"#),
            Err(ProtocolError::VersionMismatch { got: 2 })
        );
        assert_eq!(
            decode_request(br#"{"v":0,"cmd":"ping"}"#),
            Err(ProtocolError::VersionMismatch { got: 0 })
        );
        let err = ProtocolError::VersionMismatch { got: 9 };
        assert_eq!(err.code(), codes::VERSION);
        assert_eq!(
            err.to_response().body,
            ResponseBody::Error {
                code: codes::VERSION.into(),
                kind: ErrorKind::Unsupported
            }
        );
    }

    #[test]
    fn peer_policy_is_same_uid_or_root() {
        assert!(peer_uid_allowed(1000, 1000));
        assert!(peer_uid_allowed(0, 1000));
        assert!(!peer_uid_allowed(1001, 1000));
        assert!(peer_uid_allowed(0, 0));
    }

    #[test]
    fn endpoint_tag_is_stable_and_distinguishes_directories() {
        let a = tempfile::tempdir().unwrap();
        let b = tempfile::tempdir().unwrap();
        assert_eq!(endpoint_tag(a.path()), endpoint_tag(a.path()));
        assert_ne!(endpoint_tag(a.path()), endpoint_tag(b.path()));
        assert_eq!(endpoint_tag(a.path()).len(), 16);
        assert!(pipe_name("abc").starts_with(r"\\.\pipe\ProxyFilterGUI-"));
    }

    #[test]
    fn endpoint_tag_matches_before_and_after_directory_creation_and_trailing_slashes() {
        let dir = tempfile::tempdir().unwrap();
        let child = dir.path().join("not-created-yet").join("sub");
        let with_slash = std::path::PathBuf::from(format!("{}/", child.display()));
        let before = endpoint_tag(&child);
        let before_slash = endpoint_tag(&with_slash);
        std::fs::create_dir_all(&child).unwrap();
        let after = endpoint_tag(&child);
        let after_slash = endpoint_tag(&with_slash);
        assert_eq!(before, after);
        assert_eq!(before_slash, after);
        assert_eq!(after_slash, after);
    }

    #[test]
    fn error_codes_map_to_the_ipc_family() {
        for error in [
            ProtocolError::Closed,
            ProtocolError::Truncated,
            ProtocolError::Empty,
            ProtocolError::BadJson,
            ProtocolError::Timeout,
            ProtocolError::Oversize { len: 2, max: 1 },
            ProtocolError::VersionMismatch { got: 3 },
            ProtocolError::Io(io::ErrorKind::BrokenPipe),
        ] {
            assert!(error.code().starts_with("PF52"));
        }
    }
}
