//! Proxy chains: an ordered list of upstream hops that one TCP flow traverses.
//! `hops[0]` is the entry the local socket connects to; the last hop is the
//! exit that opens the connection to the destination. See `docs/PROXY_CHAIN.md`.

use crate::model::ProxyNode;
use serde::{Deserialize, Serialize};

/// Fewest hops a chain may have. A one-hop chain is just a node or group.
pub const MIN_CHAIN_HOPS: usize = 2;
/// Most hops a chain may have; bounds handshake latency and failure surface.
pub const MAX_CHAIN_HOPS: usize = 8;

/// Ordered multi-hop upstream referenced by rules and groups like a node.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProxyChain {
    pub id: String,
    pub name: String,
    /// Node or group IDs, entry first and exit last. Never another chain.
    pub hops: Vec<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub notes: String,
    /// Whole-chain probe time for this session only.
    #[serde(skip)]
    pub latency_ms: Option<u32>,
    /// Whole-chain probe outcome for this session only.
    #[serde(skip)]
    pub healthy: bool,
}

impl Default for ProxyChain {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            hops: Vec::new(),
            notes: String::new(),
            latency_ms: None,
            healthy: false,
        }
    }
}

impl std::fmt::Debug for ProxyChain {
    /// Hop IDs may embed imported labels, so only counts and health are shown.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProxyChain")
            .field("hops", &self.hops.len())
            .field("latency_ms", &self.latency_ms)
            .field("healthy", &self.healthy)
            .finish_non_exhaustive()
    }
}

/// Concrete upstream path for one TCP flow: zero or more front hops and the
/// exit node. A plain node has an empty `via`.
#[derive(Debug, Clone)]
pub struct UpstreamRoute {
    /// Hops before the exit, entry first. The local socket connects to `via[0]`
    /// when non-empty, otherwise straight to `exit`.
    pub via: Vec<ProxyNode>,
    /// Node that connects to the destination.
    pub exit: ProxyNode,
}

impl UpstreamRoute {
    /// Single-hop route through one node.
    pub fn direct(exit: ProxyNode) -> Self {
        Self {
            via: Vec::new(),
            exit,
        }
    }

    /// Node the local socket dials. Only its interface binding applies.
    pub fn entry(&self) -> &ProxyNode {
        self.via.first().unwrap_or(&self.exit)
    }

    /// Every hop after the entry, in order, ending with the exit.
    pub fn onward(&self) -> impl Iterator<Item = &ProxyNode> {
        self.via.iter().skip(1).chain(std::iter::once(&self.exit))
    }

    /// Whether this route passes through more than one proxy.
    pub fn is_chain(&self) -> bool {
        !self.via.is_empty()
    }
}
