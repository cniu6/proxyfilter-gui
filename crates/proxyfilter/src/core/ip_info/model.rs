//! Data types shared by cache, providers, and UI.

use super::*;
pub(crate) use crate::core::shared::{
    short_name, Attribution, Carrier, CountryCode, Lookup, LookupState, NodeIps, OwnIps, Place,
};

/// All fields that invalidate a cached exit when changed.
#[derive(Clone, PartialEq, Eq)]
pub(super) struct Endpoint {
    pub(super) protocol: ProxyProtocol,
    pub(super) host: String,
    pub(super) port: u16,
    pub(super) username: Option<String>,
    pub(super) password: Option<String>,
    pub(super) ipsec_psk: Option<String>,
    pub(super) cipher: Option<proxyfilter_core::ShadowsocksCipher>,
    pub(super) tls_skip_verify: bool,
    pub(super) tls_fragment: bool,
    pub(super) nic: Option<String>,
}

impl std::fmt::Debug for Endpoint {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Endpoint")
            .field("protocol", &self.protocol)
            .finish_non_exhaustive()
    }
}

/// What one lookup goes through: a node, or every hop of a chain, entry
/// first. Empty while a chain has a hop that can't be used.
pub(super) type Path = Vec<Endpoint>;

pub(super) fn path(route: Option<&UpstreamRoute>) -> Path {
    route.map_or_else(Path::new, |route| {
        route
            .via
            .iter()
            .chain(std::iter::once(&route.exit))
            .map(Endpoint::from_node)
            .collect()
    })
}

/// The route to a node or chain id as `cfg` has it now. `None` when the id is
/// neither; `Some(None)` for a chain that can't be dialed.
pub(super) fn route_to(cfg: &AppConfig, id: &str) -> Option<Option<UpstreamRoute>> {
    if let Some(node) = cfg.proxies.iter().find(|n| n.id == id) {
        return Some(Some(UpstreamRoute::direct(node.clone())));
    }
    cfg.proxy_chains
        .iter()
        .any(|c| c.id == id)
        .then(|| preview_chain_route(id, &cfg.proxies, &cfg.proxy_groups, &cfg.proxy_chains))
}

/// One queued lookup.
pub(super) struct Job {
    pub(super) id: String,
    pub(super) route: Option<UpstreamRoute>,
}

impl Endpoint {
    pub(super) fn from_node(node: &ProxyNode) -> Self {
        Self {
            protocol: node.protocol,
            host: node.host.clone(),
            port: node.port,
            username: node.username.clone(),
            password: node.password.clone(),
            ipsec_psk: node.ipsec_psk.clone(),
            cipher: node.cipher,
            tls_skip_verify: node.tls_skip_verify,
            tls_fragment: node.tls_fragment,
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

/// The lookup state of one node or chain.
pub(super) struct NodeSlot {
    pub(super) path: Path,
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
    pub(super) pending: VecDeque<Job>,
    /// Endpoint fingerprint of every configured node, so that addresses can be
    /// found in the kept book without reading the profile.
    pub(super) prints: HashMap<String, String>,
}

/// Shared cache owned by `Lifecycle`. All tasks hold a `Weak` reference so
/// shutdown can cancel them without waiting for a network timeout.
#[derive(Default)]
pub(crate) struct IpCache {
    pub(super) inner: Mutex<Inner>,
    pub(super) generation: AtomicU64,
    pub(super) worker: OnceLock<(Handle, Arc<proxyfilter_engine::LoopGuard>)>,
    pub(super) providers: Arc<ProviderState>,
    /// The live log, told about every lookup that fails.
    pub(super) log: Arc<MemoryLogRing>,
    /// Addresses and places kept across runs.
    pub(super) book: Book,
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
