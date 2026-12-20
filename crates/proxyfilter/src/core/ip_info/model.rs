//! Data types shared by cache, providers, and UI.

use super::*;

/// A two-letter ISO 3166-1 alpha-2 code, used only to derive a display flag.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct CountryCode([u8; 2]);

impl CountryCode {
    /// Accept the upper-case code and the common lower-case form; reject names,
    /// longer strings and non-ASCII text from third-party responses.
    pub(crate) fn parse(raw: &str) -> Option<Self> {
        let mut bytes = [0u8; 2];
        let trimmed = raw.trim();
        if trimmed.len() != 2 || !trimmed.bytes().all(|b| b.is_ascii_alphabetic()) {
            return None;
        }
        bytes.copy_from_slice(trimmed.as_bytes());
        bytes.make_ascii_uppercase();
        Some(Self(bytes))
    }

    /// Unicode regional-indicator pair for an ISO alpha-2 code.
    pub(crate) fn flag(self) -> String {
        self.0
            .iter()
            .map(|b| char::from_u32(0x1F1E6 + u32::from(*b - b'A')).unwrap_or('\u{FFFD}'))
            .collect()
    }
}

/// Attribution fields rendered by the view in the current language.
#[derive(Clone, Debug, Default)]
pub(crate) struct Attribution {
    pub(crate) country_code: Option<CountryCode>,
    pub(crate) country: Option<String>,
    pub(crate) region: Option<String>,
    pub(crate) city: Option<String>,
    pub(crate) isp: Option<String>,
    pub(crate) asn: Option<String>,
    /// One of the fixed [`GEO_PROVIDERS`] names, not network input.
    pub(crate) provider: &'static str,
}

/// A manual lookup that completed against a third-party service.
#[derive(Clone, Debug)]
pub(crate) struct Lookup {
    pub(crate) ip: IpAddr,
    pub(crate) attribution: Attribution,
}

/// Long-lived state of the manual lookup. Structured so a language switch
/// re-renders without repeating the request.
#[derive(Clone, Debug)]
pub(crate) enum LookupState {
    Idle,
    Running,
    Found(Lookup),
    /// Locally recognized private, loopback or reserved address: no request was made.
    Local(IpAddr),
    Failed(Problem),
}

/// The two independent public-address checks.
#[derive(Clone, Debug, Default)]
pub(crate) struct OwnIps {
    pub(crate) v4: Option<IpAddr>,
    pub(crate) v6: Option<IpAddr>,
    pub(crate) running: bool,
    pub(crate) failed_v4: Option<Problem>,
    pub(crate) failed_v6: Option<Problem>,
}

/// Echo results observed through the selected upstream, separate from its server IPs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct NodeIps {
    pub(crate) v4: Option<Ipv4Addr>,
    pub(crate) v6: Option<Ipv6Addr>,
    pub(crate) running: bool,
    pub(crate) failed: bool,
}

/// All fields that invalidate a cached exit when changed.
#[derive(Clone, PartialEq, Eq)]
pub(super) struct Endpoint {
    pub(super) protocol: ProxyProtocol,
    pub(super) host: String,
    pub(super) port: u16,
    pub(super) username: Option<String>,
    pub(super) password: Option<String>,
    pub(super) cipher: Option<proxyfilter_core::ShadowsocksCipher>,
    pub(super) tls_skip_verify: bool,
    pub(super) nic: Option<String>,
}

impl std::fmt::Debug for Endpoint {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Endpoint")
            .field("protocol", &self.protocol)
            .finish_non_exhaustive()
    }
}

impl Endpoint {
    pub(super) fn from_node(node: &ProxyNode) -> Self {
        Self {
            protocol: node.protocol,
            host: node.host.clone(),
            port: node.port,
            username: node.username.clone(),
            password: node.password.clone(),
            cipher: node.cipher,
            tls_skip_verify: node.tls_skip_verify,
            nic: node.bind_nic_id.clone(),
        }
    }
}

#[derive(Default)]
pub(super) enum ManualState {
    #[default]
    Idle,
    Running(AbortHandle),
    Found(Lookup),
    Local(IpAddr),
    Failed(Problem),
}

pub(super) enum CachedExit {
    Ok(NodeIps),
    Failed(Problem),
}

pub(super) struct Cached {
    pub(super) exit: CachedExit,
    pub(super) observed_at: Instant,
}

pub(super) struct NodeSlot {
    pub(super) endpoint: Endpoint,
    pub(super) epoch: u64,
    pub(super) running: Option<AbortHandle>,
    pub(super) cached: Option<Cached>,
}

#[derive(Default)]
pub(super) struct Inner {
    pub(super) manual: ManualState,
    pub(super) manual_epoch: u64,
    pub(super) own_epoch: u64,
    pub(super) own_running: Option<AbortHandle>,
    pub(super) own: OwnIps,
    pub(super) nodes: HashMap<String, NodeSlot>,
    pub(super) pending: VecDeque<ProxyNode>,
}

/// Shared cache owned by `Lifecycle`. All tasks hold a `Weak` reference so
/// shutdown can cancel them without waiting for a network timeout.
#[derive(Default)]
pub(crate) struct IpCache {
    pub(super) inner: Mutex<Inner>,
    pub(super) generation: AtomicU64,
    pub(super) worker: OnceLock<(Handle, Arc<proxyfilter_engine::LoopGuard>)>,
    pub(super) providers: Arc<ProviderState>,
}

/// Cooldowns are shared by all lookups, including tasks that outlive a node
/// removal. A failed or rate-limited endpoint is skipped for one minute.
#[derive(Default)]
pub(super) struct ProviderState(pub(super) Mutex<HashMap<&'static str, Instant>>);

impl ProviderState {
    pub(super) fn ready(&self, name: &'static str, now: Instant) -> bool {
        self.0.lock().get(name).is_none_or(|until| *until <= now)
    }

    pub(super) fn cool_down(&self, name: &'static str) {
        self.0
            .lock()
            .insert(name, Instant::now() + PROVIDER_COOLDOWN);
    }
}
