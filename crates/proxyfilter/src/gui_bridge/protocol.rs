//! Wire types and token/endpoint helpers for the private Core <-> GUI bridge.
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Hard frame cap for the private local UI bridge (covers full mirrors and logs).
pub(crate) const MAX_FRAME_BYTES: usize = 16 * 1024 * 1024;

/// Why the previous GUI child ended abnormally before the current one opened.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum GuiFault {
    Crashed,
    Hung,
}

/// Voluntary exit reason reported by the GUI child before quitting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum GuiExitIntent {
    /// Window closed to tray with memory release enabled (Host + tray stay alive).
    HideToTray,
    /// User explicitly exited the whole application.
    ExitApp,
    /// GPUI failed to initialize graphics (Host keeps running or notifies user).
    GraphicsInitFailed,
    /// Elevated child verified its admin token; Host exits to hand off the lock.
    ElevationHandoff,
}

/// Control commands pushed from the Core+Tray Host to the live GUI child.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum HostToGuiCmd {
    Show { seq: u64, token: Option<String> },
    Hide { seq: u64 },
    Quit { seq: u64 },
}

impl HostToGuiCmd {
    pub(crate) fn seq(&self) -> u64 {
        match self {
            Self::Show { seq, .. } | Self::Hide { seq } | Self::Quit { seq } => *seq,
        }
    }
}

/// Heartbeat emitted by the GUI child on every `__control_wait` poll.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct GuiHeartbeat {
    /// Incremented exclusively by GPUI's foreground executor timer.
    pub ui_tick_seq: u64,
    pub hwnd: isize,
    pub hidden_in_tray: bool,
    pub has_dirty_drafts: bool,
}

/// One JSON request envelope sent from the GUI child to the Host bridge server.
#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct BridgeRequest {
    pub token: String,
    pub method: String,
    pub params: serde_json::Value,
}

/// Response payload for `__control_wait`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct ControlWaitReply {
    pub cmd: Option<HostToGuiCmd>,
    pub visual_tray: bool,
    pub locale_tag: String,
}

/// Initial configuration written to the `--ui-client` child's `stdin` (never argv).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct BootstrapPayload {
    pub endpoint: String,
    pub token: String,
    pub data_dir: PathBuf,
    pub auto_activate: Option<String>,
    pub host_pid: u32,
    pub visual_tray: bool,
    pub recovered_fault: Option<GuiFault>,
    #[serde(default)]
    pub activation_token: Option<String>,
}

/// Initial configuration written to the `--ui-unlock` child's `stdin`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct UnlockBootstrap {
    pub endpoint: String,
    pub token: String,
    pub data_dir: PathBuf,
    #[serde(default)]
    pub host_pid: u32,
}

/// Passphrase attempt sent from `--ui-unlock` to the Host unlock listener.
#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct UnlockRequest {
    pub token: String,
    pub passphrase: String,
}

/// Result returned by the Host unlock listener.
#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct UnlockReply {
    pub ok: bool,
    pub code: Option<String>,
    pub text: Option<String>,
}

/// Generate a 256-bit cryptographically random hex session token.
pub(crate) fn random_token() -> String {
    let mut bytes = [0u8; 32];
    getrandom::getrandom(&mut bytes).expect("OS CSPRNG unavailable");
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Constant-time comparison for bearer session tokens.
pub(crate) fn tokens_match(expected: &str, supplied: &str) -> bool {
    let a = expected.as_bytes();
    let b = supplied.as_bytes();
    let mut diff = a.len() ^ b.len();
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= usize::from(x ^ y);
    }
    diff == 0 && !a.is_empty()
}

/// Unique private UI-bridge endpoint name distinct from the headless IPC pipe.
pub(crate) fn endpoint_name(data_dir: &Path, kind: &str) -> String {
    let tag = proxyfilter_core::ipc::endpoint_tag(data_dir);
    let pid = std::process::id();
    let mut nonce = [0u8; 6];
    let _ = getrandom::getrandom(&mut nonce);
    let suffix: String = nonce.iter().map(|b| format!("{b:02x}")).collect();
    #[cfg(windows)]
    {
        format!(r"\\.\pipe\ProxyFilterGUI-{kind}-{tag}-{pid}-{suffix}")
    }
    #[cfg(not(windows))]
    {
        let uid = unsafe { libc::geteuid() };
        let short_tag = &tag[..tag.len().min(12)];
        let dir = format!("/tmp/pf-uid-{uid}");
        format!("{dir}/{kind}-{short_tag}-{pid}-{suffix}.sock")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_match_is_exact_and_rejects_empty_or_mismatched() {
        let t = random_token();
        assert_eq!(t.len(), 64);
        assert!(tokens_match(&t, &t));
        assert!(!tokens_match("", ""));
        assert!(!tokens_match(&t, ""));
        assert!(!tokens_match(&t, &t[..63]));
        let mut flipped = t.clone();
        let last = flipped.pop().unwrap();
        flipped.push(if last == '0' { '1' } else { '0' });
        assert!(!tokens_match(&t, &flipped));
    }

    #[test]
    fn endpoint_name_differs_from_headless_ipc_endpoint() {
        let dir = tempfile::tempdir().unwrap();
        let ui = endpoint_name(dir.path(), "ui");
        let ipc_tag = proxyfilter_core::ipc::endpoint_tag(dir.path());
        #[cfg(windows)]
        {
            let headless = proxyfilter_core::ipc::pipe_name(&ipc_tag);
            assert_ne!(ui, headless);
            assert!(ui.starts_with(r"\\.\pipe\ProxyFilterGUI-ui-"));
        }
        #[cfg(not(windows))]
        {
            assert!(ui.len() < 100, "unix socket path must fit sun_path: {ui}");
            assert!(!ui.ends_with("proxyfilter.sock"));
            let _ = ipc_tag;
        }
    }

    #[test]
    fn bootstrap_payloads_default_optional_fields_for_older_senders() {
        let client: BootstrapPayload = serde_json::from_value(serde_json::json!({
            "endpoint": "ep",
            "token": "tok",
            "data_dir": "data",
            "auto_activate": null,
            "host_pid": 42,
            "visual_tray": true,
            "recovered_fault": null,
        }))
        .unwrap();
        assert_eq!(client.activation_token, None);

        let with_token = BootstrapPayload {
            activation_token: Some("act-123".into()),
            ..client
        };
        let decoded: BootstrapPayload =
            serde_json::from_slice(&serde_json::to_vec(&with_token).unwrap()).unwrap();
        assert_eq!(decoded.activation_token.as_deref(), Some("act-123"));

        let unlock: UnlockBootstrap = serde_json::from_value(serde_json::json!({
            "endpoint": "ep",
            "token": "tok",
            "data_dir": "data",
        }))
        .unwrap();
        assert_eq!(unlock.host_pid, 0);

        let unlock_with_pid = UnlockBootstrap {
            host_pid: 99,
            ..unlock
        };
        let decoded_unlock: UnlockBootstrap =
            serde_json::from_slice(&serde_json::to_vec(&unlock_with_pid).unwrap()).unwrap();
        assert_eq!(decoded_unlock.host_pid, 99);
    }
}
